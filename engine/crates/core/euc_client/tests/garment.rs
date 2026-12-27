//! Garments authored in a file (CHAR-43): a `.garment.ron` and a painted model, loaded loose and
//! cooked, give the garment that code would name. The model is built here as glTF bytes from the
//! garment tests' figure, so no asset is added.

mod cape;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use euc_animation::{CapsuleEnd, RagdollBoneDecl, RagdollProfile, RagdollRig, Skeleton};
use euc_asset_db::{AssetDb, DbSettings};
use euc_asset_pipeline::ir::SceneIr;
use euc_asset_pipeline::{
    make_glb, simplify_mesh, CookMode, CookTarget, Cooker, PipelineSettings, SimplifySettings,
};
use euc_char_render::{CharacterClothDesc, CharacterFeature, ClothLodMesh, ClothSheen};
use euc_client::{
    mesh_data_from_ir, wear_garment, ClothBody, ClothCapsule, Content, ContentSource, GarmentCloth,
    GarmentDef, GarmentError, GarmentLod, GarmentPins, PaintChannel, GARMENT_VERSION,
};
use euc_math::Vec3;
use euc_physics::{ClothDesc, ClothMesh};
use euc_renderer::{MaterialParams, Renderer, RendererDesc};
use euc_rhi::Device;

use cape::{Stage, COLUMNS, ROWS, SHOULDERS};

const FILE: &str = r#"(
    version: 1,
    mesh: "ranger",
    material: "cape",
    anchor: "spine",
    pinned: Painted(channel: Red, over: 0.5),
    cloth: (density: 0.4, bend_compliance: 0.3, thickness: 0.015),
    sheen: Some((amount: 0.5, roughness: 0.6)),
    body: [
        (joint: "spine", end: Offset((0.0, 0.2, 0.0)), radius: 0.14),
        (joint: "thigh_l", end: Joint("calf_l"), radius: 0.085),
        (joint: "thigh_r", end: Joint("calf_r"), radius: 0.085),
    ],
)"#;

/// Bytes of a glTF binary buffer and the JSON of its views and accessors.
#[derive(Default)]
struct Buffer {
    bin: Vec<u8>,
    views: Vec<String>,
    accessors: Vec<String>,
}

impl Buffer {
    /// Adds an accessor of `count` elements and returns its number.
    fn add(
        &mut self,
        bytes: Vec<u8>,
        component: u32,
        count: usize,
        kind: &str,
        more: &str,
    ) -> usize {
        while !self.bin.len().is_multiple_of(4) {
            self.bin.push(0);
        }
        self.views.push(format!(
            r#"{{"buffer":0,"byteOffset":{},"byteLength":{}}}"#,
            self.bin.len(),
            bytes.len()
        ));
        self.bin.extend(bytes);
        self.accessors.push(format!(
            r#"{{"bufferView":{},"componentType":{component},"count":{count},"type":"{kind}"{more}}}"#,
            self.views.len() - 1
        ));
        self.accessors.len() - 1
    }

    fn floats<const N: usize>(&mut self, v: &[[f32; N]], kind: &str, more: &str) -> usize {
        let bytes = v.iter().flatten().flat_map(|x| x.to_le_bytes()).collect();
        self.add(bytes, 5126, v.len(), kind, more)
    }
}

/// The garment tests' figure as a `.glb`: its body and its cape are two primitives of one mesh,
/// "ranger", on the biped's joints. The cape's top row is painted red; everything else is
/// painted a red that is 2^-14 below the file's threshold.
fn ranger() -> Vec<u8> {
    let figure = cape::figure();
    let mut buffer = Buffer::default();
    let mut primitives = Vec::new();
    for (k, range) in figure.submeshes.iter().enumerate() {
        let indices = &figure.indices[range.start as usize..range.end as usize];
        let (first, last) = (
            *indices.iter().min().unwrap() as usize,
            *indices.iter().max().unwrap() as usize,
        );
        let run = first..last + 1;
        let positions = &figure.positions[run.clone()];
        let bound = |f: fn(f32, f32) -> f32, from: f32| -> [f32; 3] {
            std::array::from_fn(|c| positions.iter().map(|p| p[c]).fold(from, f))
        };
        let bounds = format!(
            r#","min":{:?},"max":{:?}"#,
            bound(f32::min, f32::MAX),
            bound(f32::max, f32::MIN)
        );
        let colours: Vec<[f32; 4]> = (0..positions.len())
            .map(|i| {
                let held = k == 1 && i < COLUMNS as usize;
                let off = 1.0 / 16384.0;
                [if held { 0.5 + off } else { 0.5 - off }, 0.25, 0.0, 1.0]
            })
            .collect();
        let joints: Vec<u8> = figure.joints[run.clone()]
            .iter()
            .flatten()
            .map(|j| *j as u8)
            .collect();
        let p = buffer.floats(positions, "VEC3", &bounds);
        let n = buffer.floats(&figure.normals[run.clone()], "VEC3", "");
        let c = buffer.floats(&colours, "VEC4", "");
        let j = buffer.add(joints, 5121, positions.len(), "VEC4", "");
        let w = buffer.floats(&figure.weights[run], "VEC4", "");
        let own: Vec<u8> = indices
            .iter()
            .flat_map(|i| (i - first as u32).to_le_bytes())
            .collect();
        let i = buffer.add(own, 5125, indices.len(), "SCALAR", "");
        primitives.push(format!(
            r#"{{"attributes":{{"POSITION":{p},"NORMAL":{n},"COLOR_0":{c},"JOINTS_0":{j},"WEIGHTS_0":{w}}},"indices":{i},"material":{k}}}"#
        ));
    }
    let skeleton = euc_animation::fixture::biped();
    let binds: Vec<[f32; 16]> = skeleton
        .inverse_bind
        .iter()
        .map(|m| std::array::from_fn(|k| m[k / 4][k % 4]))
        .collect();
    let binds = buffer.floats(&binds, "MAT4", "");
    // The joints are nodes 0 to 9, and the mesh is node 10.
    let nodes: Vec<String> = skeleton
        .joints
        .iter()
        .enumerate()
        .map(|(at, joint)| {
            let children: Vec<usize> = (0..skeleton.joints.len())
                .filter(|k| skeleton.joints[*k].parent == Some(at as u32))
                .collect();
            let children = if children.is_empty() {
                String::new()
            } else {
                format!(r#","children":{children:?}"#)
            };
            format!(
                r#"{{"name":"{}","translation":{:?}{children}}}"#,
                joint.name, joint.rest.translation
            )
        })
        .collect();
    let count = nodes.len();
    let json = format!(
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0,{count}]}}],
"nodes":[{},{{"name":"ranger","mesh":0,"skin":0}}],
"skins":[{{"name":"biped","joints":{:?},"inverseBindMatrices":{binds}}}],
"meshes":[{{"name":"ranger","primitives":[{}]}}],
"materials":[{{"name":"coat"}},{{"name":"cape","doubleSided":true}}],
"accessors":[{}],"bufferViews":[{}],"buffers":[{{"byteLength":{}}}]}}"#,
        nodes.join(","),
        (0..count).collect::<Vec<_>>(),
        primitives.join(","),
        buffer.accessors.join(","),
        buffer.views.join(","),
        buffer.bin.len()
    );
    make_glb(json.as_bytes(), &buffer.bin)
}

/// A project of its own for each test, removed when it drops.
struct Project(PathBuf);

impl Project {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("euc-garment-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("content")).unwrap();
        std::fs::write(dir.join("content/ranger.glb"), ranger()).unwrap();
        std::fs::write(dir.join("content/ranger.garment.ron"), FILE).unwrap();
        Self(dir)
    }

    /// The scene and the garment file, from the folder.
    fn loose(&self) -> (SceneIr, GarmentDef) {
        load(ContentSource::Folder(self.0.join("content")))
    }

    /// The same two, from a playtest package.
    fn cooked(&self) -> (SceneIr, GarmentDef) {
        let content = self.0.join("content");
        let settings = PipelineSettings {
            local_parallelism: 2,
            ddc_local_max_gb: 1,
            ..PipelineSettings::default()
        };
        let cooker = Cooker::with_settings(&self.0, &content, settings).unwrap();
        let mut db = AssetDb::open(&content, DbSettings::default()).unwrap();
        let out = self.0.join("cooked");
        let report = cooker
            .cook(
                &mut db,
                &CookTarget::editor(),
                CookMode::Playtest,
                Some(&out),
            )
            .unwrap();
        for source in &report.sources {
            assert_eq!(source.error, None, "{}", source.path);
        }
        load(ContentSource::Package(report.package.expect("a package")))
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn load(source: ContentSource) -> (SceneIr, GarmentDef) {
    let content = Content::open(source).unwrap();
    let def = GarmentDef::from_ron(&content.text("ranger.garment.ron").unwrap()).unwrap();
    (content.require_scene("ranger.glb").unwrap(), def)
}

fn skeleton(scene: &SceneIr) -> Skeleton {
    Skeleton::from_scene(scene, 0).unwrap()
}

/// The positions of `vertices`, to a tenth of a millimetre.
fn places(scene: &SceneIr, vertices: &[u32]) -> BTreeSet<[i32; 3]> {
    let mesh = &scene.meshes[0];
    let place = |v: &u32| mesh.positions[*v as usize].map(|x| (x * 1e4).round() as i32);
    vertices.iter().map(place).collect()
}

/// The cook joins and renumbers vertices, and the pins are the authored ones all the same.
#[test]
fn the_cook_renumbers_and_the_pins_follow() {
    let project = Project::new("cook");
    let (loose, def) = project.loose();
    let (cooked, cooked_def) = project.cooked();
    assert_eq!(def, cooked_def, "the file cooks as data");
    let a = def.bind(&loose, &skeleton(&loose)).unwrap();
    let b = def.bind(&cooked, &skeleton(&cooked)).unwrap();
    let figure = cape::figure();
    let cape_start = figure.positions.len() - (COLUMNS * ROWS) as usize;
    let authored: BTreeSet<[i32; 3]> = figure.positions[cape_start..][..COLUMNS as usize]
        .iter()
        .map(|p| p.map(|x| (x * 1e4).round() as i32))
        .collect();
    assert_eq!(authored.len(), COLUMNS as usize);
    assert_eq!(places(&loose, &a.desc.pinned), authored);
    assert_eq!(places(&cooked, &b.desc.pinned), authored);
    assert_ne!(a.desc.pinned, b.desc.pinned, "the cook renumbered nothing");
    // What a number in a file would have done.
    assert_ne!(places(&cooked, &a.desc.pinned), authored);
    let spine = skeleton(&loose).find("spine").unwrap();
    assert_eq!((a.part, a.desc.anchor, &a.body), (1, spine, &b.body));
    assert_eq!(b.part, 1);
}

#[test]
fn painted_and_weighted_pins_pick_what_is_authored() {
    let project = Project::new("pins");
    let (mut scene, mut def) = project.loose();
    let skeleton = skeleton(&scene);
    let first = {
        let cape = scene.meshes[0].submeshes[1];
        let own = &scene.meshes[0].indices[cape.first_index as usize..];
        *own.iter().min().unwrap()
    };
    let count = COLUMNS * ROWS;
    // One vertex a hair over the value, one a hair under, one at it, in each channel in turn.
    for (c, channel) in [
        PaintChannel::Red,
        PaintChannel::Green,
        PaintChannel::Blue,
        PaintChannel::Alpha,
    ]
    .into_iter()
    .enumerate()
    {
        for colour in &mut scene.meshes[0].colors {
            *colour = [1.0; 4];
            colour[c] = 0.0;
        }
        for (v, x) in [(3, 0.5 + f32::EPSILON), (4, 0.5 - f32::EPSILON), (5, 0.5)] {
            scene.meshes[0].colors[(first + v) as usize][c] = x;
        }
        // The body's paint is nobody's pin.
        scene.meshes[0].colors[0][c] = 1.0;
        def.pinned = GarmentPins::Painted { channel, over: 0.5 };
        let garment = def.bind(&scene, &skeleton).unwrap();
        assert_eq!(garment.desc.pinned, [first + 3], "{channel:?}");
    }
    // Every other column has a quarter of its weight on the pelvis.
    let pins = |def: &mut GarmentDef, joints: &[&str], over: f32| {
        def.pinned = GarmentPins::Weighted {
            joints: joints.iter().map(|j| j.to_string()).collect(),
            over,
        };
        def.bind(&scene, &skeleton).map(|g| g.desc.pinned)
    };
    let columns = |odd: u32| -> Vec<u32> {
        (0..count)
            .filter(|i| i % COLUMNS % 2 == odd)
            .map(|i| first + i)
            .collect()
    };
    assert_eq!(pins(&mut def, &["pelvis"], 0.2), Ok(columns(1)));
    assert_eq!(pins(&mut def, &["spine"], 0.75), Ok(columns(0)), "at it");
    let all = pins(&mut def, &["spine", "pelvis"], 0.9);
    let picked = count as usize;
    assert!(
        matches!(all, Err(GarmentError::Pins { picked: p, of, .. }) if p == picked && of == picked),
        "both joints together hold all of it: {all:?}"
    );
    let none = pins(&mut def, &["pelvis"], 0.25);
    assert!(matches!(none, Err(GarmentError::Pins { picked: 0, .. })));
}

/// Every refusal says what it refuses.
#[test]
fn each_mistake_is_named() {
    let project = Project::new("mistakes");
    let (scene, good) = project.loose();
    let skeleton = skeleton(&scene);
    assert!(good.bind(&scene, &skeleton).is_ok());
    type Change = fn(&mut GarmentDef, &mut SceneIr);
    let cases: &[(Change, &[&str])] = &[
        (|d, _| d.version = 7, &["version 7", "reads 1"]),
        (|d, _| d.mesh = Some(String::new()), &["mesh is empty"]),
        (|d, _| d.material.clear(), &["material is empty"]),
        (|d, _| d.anchor.clear(), &["anchor is empty"]),
        (|d, _| paint(d, 1.0), &["over 1"]),
        (|d, _| paint(d, -0.1), &["over -0.1"]),
        (|d, _| paint(d, f32::NAN), &["over NaN"]),
        (|d, _| weigh(d, &[]), &["names no joints"]),
        (|d, _| d.cloth.density = 0.0, &["cloth", "density 0"]),
        (|d, _| d.cloth.substeps = 0, &["cloth", "substep"]),
        (|d, _| d.cloth.thickness = f32::NAN, &["cloth", "thickness"]),
        (
            |d, _| {
                d.sheen = Some(ClothSheen {
                    amount: 3.0,
                    roughness: 0.6,
                })
            },
            &["ClothSheen", "amount: 3.0"],
        ),
        (|d, _| d.body[1].radius = 0.0, &["thigh_l", "radius of 0"]),
        (
            |d, _| d.body[0].end = CapsuleEnd::Offset((0.0, f32::INFINITY, 0.0)),
            &["spine", "inf"],
        ),
        (
            |d, _| d.body = vec![d.body[0].clone(); 257],
            &["257 capsules", "256"],
        ),
        (|d, _| d.lods = vec![lod("", "cape")], &["needs a mesh"]),
        (|d, _| d.lods = vec![lod("elf", "cape")], &["\"elf\""]),
        (
            |d, s| {
                light(s);
                d.lods = vec![lod("light", "cloak")];
            },
            &["\"light\"", "\"cloak\""],
        ),
        (
            |d, _| d.lods = vec![lod("ranger", "cape")],
            &["lods", "\"ranger\"", "already"],
        ),
        (
            |d, s| {
                light(s);
                d.lods = vec![lod("light", "cape"); 2];
            },
            &["lods", "\"light\"", "already"],
        ),
        (
            |d, s| {
                light(s);
                d.lods = vec![lod("light", "cape")];
                let at = s.meshes[1].submeshes[1].first_index as usize;
                s.meshes[1].indices[at - 1] = s.meshes[1].indices[at];
            },
            &["mesh \"light\"", "vertex ", "\"coat\""],
        ),
        (|d, _| d.mesh = Some("elf".into()), &["\"elf\"", "ranger"]),
        (
            |d, s| {
                d.mesh = None;
                let mut second = s.meshes[0].clone();
                second.name = "twin".into();
                s.meshes.push(second);
            },
            &["names no `mesh`", "ranger", "twin"],
        ),
        (|_, s| s.meshes[0].joints.clear(), &["\"ranger\"", "[]"]),
        (
            |d, _| d.material = "cloak".into(),
            &["0 submeshes", "\"cloak\"", "coat", "cape"],
        ),
        (
            |_, s| s.materials[0].name = "cape".into(),
            &["2 submeshes", "\"cape\""],
        ),
        (|d, _| d.anchor = "tail".into(), &["anchor", "\"tail\""]),
        (|d, _| weigh(d, &["wing"]), &["pinned", "\"wing\""]),
        (|d, _| d.body[2].joint = "fin".into(), &["body", "\"fin\""]),
        (
            |d, _| d.body[0].end = CapsuleEnd::Joint("horn".into()),
            &["body", "\"horn\""],
        ),
        (
            |_, s| s.meshes[0].colors.clear(),
            &["painted", "\"ranger\"", "no painted colours"],
        ),
        (|d, _| paint(d, 0.9), &["0 of the 600", "\"cape\""]),
        (|d, _| paint(d, 0.1), &["600 of the 600", "\"cape\""]),
        (
            |_, s| {
                // The body's last triangle takes the cape's first corner.
                let at = s.meshes[0].submeshes[1].first_index as usize;
                s.meshes[0].indices[at - 1] = s.meshes[0].indices[at];
            },
            &["vertex ", " at [", "\"cape\"", "\"coat\"", "separate"],
        ),
        (
            |_, s| {
                // A triangle fewer at the cape's first corner leaves a vertex between unused.
                let cape = s.meshes[0].submeshes[1];
                let run = cape.first_index as usize..;
                let lone = s.meshes[0].indices[run.clone()].iter().min().unwrap() + 1;
                for i in &mut s.meshes[0].indices[run] {
                    if *i == lone {
                        *i += 1;
                    }
                }
            },
            &["between the vertices of \"cape\""],
        ),
        (
            |_, s| {
                let mesh = &mut s.meshes[0];
                let extra = euc_physics::MAX_CLOTH_VERTICES;
                let from = mesh.positions.len() as u32;
                mesh.positions.extend(vec![[0.0; 3]; extra]);
                for i in from..from + extra as u32 {
                    mesh.indices.extend([i; 3]);
                }
                mesh.submeshes[1].index_count += 3 * extra as u32;
            },
            &["\"cape\"", "the most is"],
        ),
    ];
    for (change, words) in cases {
        let (mut def, mut scene) = (good.clone(), scene.clone());
        change(&mut def, &mut scene);
        let error = def
            .bind(&scene, &skeleton)
            .expect_err(&format!("{words:?} was let through"))
            .to_string();
        for word in *words {
            assert!(error.contains(word), "{word:?} is not in: {error}");
        }
    }
}

/// A garment split from the coat by its material alone has its own copies of the edge's vertices,
/// until the cook joins them.
#[test]
fn a_seam_the_cook_would_join_is_refused() {
    let project = Project::new("seam");
    let (mut scene, def) = project.loose();
    let skeleton = skeleton(&scene);
    assert!(def.check(&scene, &skeleton).is_ok());
    // The coat's last corner becomes a copy of the cape's first.
    let mesh = &mut scene.meshes[0];
    let at = mesh.submeshes[1].first_index as usize;
    let (from, copy) = (mesh.indices[at] as usize, mesh.positions.len());
    mesh.positions.push(mesh.positions[from]);
    mesh.normals.push(mesh.normals[from]);
    mesh.colors.push(mesh.colors[from]);
    mesh.joints.push(mesh.joints[from]);
    mesh.weights.push(mesh.weights[from]);
    assert!(mesh.tangents.is_empty() && mesh.uv0.is_empty() && mesh.uv1.is_empty());
    mesh.indices[at - 1] = copy as u32;
    assert!(def.bind(&scene, &skeleton).is_ok(), "the source files bind");
    let got = def.check(&scene, &skeleton);
    assert!(matches!(got, Err(GarmentError::Shared { .. })), "{got:?}");
    // A millimetre apart they stay two.
    scene.meshes[0].positions[copy][2] += 0.001;
    let moved = def.check(&scene, &skeleton);
    assert_eq!(moved, def.bind(&scene, &skeleton));
    assert!(moved.is_ok(), "{moved:?}");
}

fn lod(mesh: &str, material: &str) -> GarmentLod {
    GarmentLod {
        mesh: mesh.into(),
        material: material.into(),
    }
}

/// Adds the lighter mesh "light": the cook's own reduction of the ranger to half its triangles.
fn light(scene: &mut SceneIr) {
    let settings = SimplifySettings {
        max_triangles: scene.meshes[0].indices.len() / 6,
        max_error: 0.02,
        force_count: false,
    };
    let (mut mesh, _) = simplify_mesh(&scene.meshes[0], &settings).unwrap();
    mesh.name = "light".into();
    scene.meshes.push(mesh);
}

/// A lighter mesh made by the engine's own reduction takes the garment, and follows it.
#[test]
fn a_lighter_mesh_wears_the_garment() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (mut scene, mut def) = Project::new("light").loose();
    light(&mut scene);
    def.lods = vec![lod("light", "cape")];
    let garment = def.check(&scene, &skeleton(&scene)).unwrap();
    assert_eq!(garment.lods, [(1, 1)]);
    let (full, lighter) = (&scene.meshes[0], &scene.meshes[1]);
    assert!(lighter.indices.len() < full.indices.len() * 3 / 4);

    let mut renderer = Renderer::new(&device, RendererDesc::default()).unwrap();
    let feature = CharacterFeature::new();
    let characters = feature.characters();
    renderer.add_feature(Box::new(feature)).unwrap();
    let data = [full, lighter].map(mesh_data_from_ir);
    let [mesh, light] = [&data[0], &data[1]].map(|data| {
        let scene = renderer.scene_mut();
        characters.add_mesh(&device, scene, data).unwrap()
    });
    let lods: Vec<ClothLodMesh<'_>> = garment
        .lods
        .iter()
        .map(|(at, part)| ClothLodMesh {
            mesh: light,
            data: &data[*at],
            part: *part,
        })
        .collect();
    let part = characters
        .cloth_part_with_lods(mesh, &data[0], garment.part, &lods)
        .unwrap();
    assert!(part.draws(mesh) && part.draws(light));
}

fn paint(def: &mut GarmentDef, over: f32) {
    let channel = PaintChannel::Red;
    def.pinned = GarmentPins::Painted { channel, over };
}

fn weigh(def: &mut GarmentDef, joints: &[&str]) {
    def.pinned = GarmentPins::Weighted {
        joints: joints.iter().map(|j| j.to_string()).collect(),
        over: 0.5,
    };
}

#[test]
fn the_file_round_trips() {
    let mut def = GarmentDef::from_ron(FILE).unwrap();
    for pass in 0..2 {
        let text = def.to_ron().unwrap();
        assert_eq!(GarmentDef::from_ron(&text).as_ref(), Ok(&def), "{text}");
        assert_eq!(text.contains("\n    mesh:"), pass == 0, "{text}");
        weigh(&mut def, &["spine", "head"]);
        def.lods.push(lod("light", "cape"));
        (def.mesh, def.sheen) = (None, None);
    }
    def.version = 2;
    assert_eq!(def.to_ron(), Err(GarmentError::Version(2)));
}

#[test]
fn unknown_fields_and_versions_are_refused() {
    for (from, to) in [
        ("anchor:", "colour: 1, anchor:"),
        ("(density:", "(gravity: 1.0, density:"),
        ("(amount:", "(tint: 1.0, amount:"),
        ("radius: 0.14", "radius: 0.14, mass: 2.0"),
        ("channel: Red", "channel: Red, pins: 3"),
        (
            "body:",
            "lods: [(mesh: \"a\", material: \"b\", part: 1)], body:",
        ),
        ("material: \"cape\",", ""),
    ] {
        let text = FILE.replacen(from, to, 1);
        assert_ne!(text, FILE);
        let got = GarmentDef::from_ron(&text);
        assert!(matches!(got, Err(GarmentError::Ron(_))), "{to}: {got:?}");
    }
    // A later version says so first, whatever else it has.
    let later = FILE.replacen("version: 1", "version: 2, layers: 3", 1);
    let got = GarmentDef::from_ron(&later);
    assert_eq!(got, Err(GarmentError::Version(2)));
}

#[test]
fn left_out_values_are_the_defaults() {
    let short = r#"(version: 1, material: "cape", anchor: "spine",
        pinned: Weighted(joints: ["spine"], over: 0.9))"#;
    let def = GarmentDef::from_ron(short).unwrap();
    assert_eq!(def.version, GARMENT_VERSION);
    assert_eq!((def.mesh.as_ref(), def.sheen), (None, None));
    assert_eq!(def.body, []);
    assert_eq!(def.lods, []);
    let (scene, _) = Project::new("defaults").loose();
    let garment = def.bind(&scene, &skeleton(&scene)).unwrap();
    let plain = ClothDesc::new(ClothMesh::default(), Vec::new());
    assert_eq!(garment.desc.cloth, plain);
    assert_eq!(garment.body, ClothBody::new(Vec::new()));
    // One value given leaves the others.
    let one = short.replacen("pinned", "cloth: (friction: 0.7), pinned", 1);
    let expected = GarmentCloth {
        friction: 0.7,
        ..GarmentCloth::default()
    };
    assert_eq!(GarmentDef::from_ron(&one).unwrap().cloth, expected);
}

/// The file's garment moves bit for bit as the one that code names on the same mesh.
#[test]
fn an_authored_cape_is_the_coded_one() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (scene, def) = Project::new("worn").cooked();
    let skeleton = Arc::new(skeleton(&scene));
    let garment = def.bind(&scene, &skeleton).unwrap();
    assert_eq!(
        garment.sheen,
        Some(ClothSheen {
            amount: 0.5,
            roughness: 0.6
        })
    );
    let mut renderer = Renderer::new(&device, RendererDesc::default()).unwrap();
    let feature = CharacterFeature::new();
    let characters = feature.characters();
    renderer.add_feature(Box::new(feature)).unwrap();
    let data = mesh_data_from_ir(&scene.meshes[garment.mesh]);
    let mesh = characters
        .add_mesh(&device, renderer.scene_mut(), &data)
        .unwrap();
    let material = renderer.scene_mut().add_material(MaterialParams::default());
    let part = characters.cloth_part(mesh, &data, garment.part).unwrap();

    let joint = |name| skeleton.find(name).unwrap();
    let coded = CharacterClothDesc {
        anchor: joint("spine"),
        pinned: part
            .vertices()
            .filter(|v| (data.positions[*v as usize][1] - SHOULDERS).abs() < 1e-4)
            .collect(),
        cloth: ClothDesc {
            density: 0.4,
            bend_compliance: 0.3,
            thickness: 0.015,
            ..ClothDesc::new(ClothMesh::default(), Vec::new())
        },
    };
    let capsule = |joint, to, radius| ClothCapsule {
        joint,
        from: Vec3::ZERO,
        to,
        radius,
    };
    let leg = Vec3::new(0.0, -0.4, 0.0);
    let body = ClothBody::new(vec![
        capsule(joint("spine"), Vec3::new(0.0, 0.2, 0.0), 0.14),
        capsule(joint("thigh_l"), leg, 0.085),
        capsule(joint("thigh_r"), leg, 0.085),
    ]);
    let run = |desc: &CharacterClothDesc, body: &ClothBody| {
        let mut stage = Stage::new(&characters, Some(2));
        stage.graph = cape::graph_on(Arc::clone(&skeleton));
        let entity = stage.spawn(mesh, material, cape::at(0.0, 0.0, 0.0));
        wear_garment(&mut stage.world, entity, &part, desc, body.clone()).unwrap();
        stage.set_speed(entity, 1.4);
        let mut shapes = Vec::new();
        for _ in 0..60 {
            stage.walk(entity, 1.4 * cape::DT);
            assert_eq!(stage.counts(), (1, 0, 0), "{:?}", stage.stats());
            let bits = |p: &Vec3| [p.x, p.y, p.z].map(f32::to_bits);
            shapes.push(stage.cape(entity).iter().map(bits).collect::<Vec<_>>());
        }
        shapes
    };
    let authored = run(&garment.desc, &garment.body);
    assert_ne!(authored[0], authored[59], "it moves");
    assert!(authored == run(&coded, &body));
}

/// The same joints, ends and radii give the capsules a ragdoll's rig gives.
#[test]
fn capsules_match_a_ragdolls() {
    let (scene, mut def) = Project::new("ragdoll").loose();
    // A ragdoll lists its root first.
    let mut hips = def.body[0].clone();
    (hips.joint, hips.end) = ("pelvis".into(), CapsuleEnd::Joint("spine".into()));
    def.body.insert(0, hips);
    let skeleton = Arc::new(skeleton(&scene));
    let profile = RagdollProfile {
        bones: def
            .body
            .iter()
            .map(|c| RagdollBoneDecl {
                joint: c.joint.clone(),
                end: c.end.clone(),
                radius: c.radius,
                mass: 5.0,
                swing: 0.5,
                twist: 0.3,
            })
            .collect(),
    };
    let rig = RagdollRig::new(&profile, &skeleton).unwrap();
    let garment = def.bind(&scene, &skeleton).unwrap();
    assert_eq!(garment.body, ClothBody::from_ragdoll(&rig));
    assert_eq!(garment.body.capsules.len(), 4);
}
