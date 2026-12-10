//! LGT-30: every static mesh the asset cook makes carries its distance field and surface
//! cards, as sub-assets beside it, deterministic and cached; opted-out, skinned and morphing
//! meshes get none; project and asset settings reach the bakers; and the size of fields and
//! cards against their cooked meshes over a corpus of engine-made meshes.

use std::path::PathBuf;
use std::sync::Arc;

use euc_asset_db::{types, AssetDb, AssetId, DbSettings, ImporterMeta, MetaFile};
use euc_asset_pipeline::{
    decode_cooked_mesh, encode_cooked_mesh, make_glb, optimize_mesh, Artifact, CookMode,
    CookReport, CookTarget, Cooker, DerivedDataCache, MeshIr, MeshProcessor, MeshProcessorCtx,
    MeshProcessorInput, PipelineSettings, StepRunner,
};
use euc_lighting::mesh_cards::{MeshCards, MESH_CARDS_TYPE};
use euc_lighting::mesh_sdf::{MeshSdf, MESH_SDF_TYPE};
use euc_lighting_bake::{
    bake_mesh_sdf, mesh_gi_keys, place_surface_cards, MeshGiAssetSettings, MeshGiMode,
    MeshGiProcessor, MeshGiSettings, MeshSdfBaker, SurfaceCardBaker,
};
use euc_reflect::settings::SettingValue;

// ---------- Meshes ----------

type Mesh = (Vec<[f32; 3]>, Vec<u32>);

fn normalize(a: [f32; 3]) -> [f32; 3] {
    let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    a.map(|v| v / l)
}

/// Appends the box `[min, max]`, wound to face out.
fn push_box(mesh: &mut Mesh, min: [f32; 3], max: [f32; 3]) {
    let base = mesh.0.len() as u32;
    for i in 0..8u32 {
        mesh.0.push([
            if i & 1 == 0 { min[0] } else { max[0] },
            if i & 2 == 0 { min[1] } else { max[1] },
            if i & 4 == 0 { min[2] } else { max[2] },
        ]);
    }
    for t in [
        [0, 2, 1],
        [1, 2, 3],
        [4, 5, 6],
        [5, 7, 6],
        [0, 1, 4],
        [1, 5, 4],
        [2, 6, 3],
        [3, 6, 7],
        [0, 4, 2],
        [2, 4, 6],
        [1, 3, 5],
        [3, 7, 5],
    ] {
        mesh.1.extend(t.iter().map(|i| base + i));
    }
}

fn cube(min: [f32; 3], max: [f32; 3]) -> Mesh {
    let mut mesh = (Vec::new(), Vec::new());
    push_box(&mut mesh, min, max);
    mesh
}

/// A small integer hash in `[-1, 1]`: the corpus's only noise, so it is the same everywhere.
fn noise(i: u32, seed: u32) -> f32 {
    let mut x = i.wrapping_mul(0x9E37_79B9) ^ seed.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    (x & 0xFFFF) as f32 / 32767.5 - 1.0
}

/// An icosphere of radius `r`, subdivided `levels` times, wound to face out; with `bumps`,
/// each vertex moves along its normal by up to that share of the radius (a rock, a statue).
fn icosphere(r: f32, levels: u32, bumps: f32) -> Mesh {
    let t = (1.0 + 5.0f32.sqrt()) / 2.0;
    let mut positions: Vec<[f32; 3]> = [
        [-1.0, t, 0.0],
        [1.0, t, 0.0],
        [-1.0, -t, 0.0],
        [1.0, -t, 0.0],
        [0.0, -1.0, t],
        [0.0, 1.0, t],
        [0.0, -1.0, -t],
        [0.0, 1.0, -t],
        [t, 0.0, -1.0],
        [t, 0.0, 1.0],
        [-t, 0.0, -1.0],
        [-t, 0.0, 1.0],
    ]
    .map(normalize)
    .to_vec();
    let mut tris: Vec<[u32; 3]> = vec![
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];
    for _ in 0..levels {
        let mut mids = std::collections::BTreeMap::new();
        let mut mid = |a: u32, b: u32, positions: &mut Vec<[f32; 3]>| -> u32 {
            *mids.entry((a.min(b), a.max(b))).or_insert_with(|| {
                let (p, q) = (positions[a as usize], positions[b as usize]);
                positions.push(normalize([
                    (p[0] + q[0]) * 0.5,
                    (p[1] + q[1]) * 0.5,
                    (p[2] + q[2]) * 0.5,
                ]));
                positions.len() as u32 - 1
            })
        };
        let mut next = Vec::with_capacity(tris.len() * 4);
        for [a, b, c] in tris {
            let ab = mid(a, b, &mut positions);
            let bc = mid(b, c, &mut positions);
            let ca = mid(c, a, &mut positions);
            next.extend([[a, ab, ca], [b, bc, ab], [c, ca, bc], [ab, bc, ca]]);
        }
        tris = next;
    }
    let positions = positions
        .iter()
        .enumerate()
        .map(|(i, p)| p.map(|v| v * r * (1.0 + bumps * noise(i as u32, 7))))
        .collect();
    (positions, tris.into_iter().flatten().collect())
}

/// A closed cylinder (a barrel, a pillar) of `segments` sides around +y.
fn cylinder(r: f32, h: f32, segments: u32) -> Mesh {
    let mut positions = vec![[0.0, 0.0, 0.0], [0.0, h, 0.0]];
    let mut indices = Vec::new();
    // A regular polygon by rotating one step at a time: only + - * / and sqrt.
    let step = std::f32::consts::TAU / segments as f32;
    let (c, s) = cos_sin(step);
    let (mut x, mut z) = (r, 0.0f32);
    for _ in 0..segments {
        positions.push([x, 0.0, z]);
        positions.push([x, h, z]);
        (x, z) = (x * c - z * s, x * s + z * c);
    }
    for i in 0..segments {
        let (a0, a1) = (2 + 2 * i, 3 + 2 * i);
        let (b0, b1) = (2 + 2 * ((i + 1) % segments), 3 + 2 * ((i + 1) % segments));
        indices.extend([a0, a1, b0, b0, a1, b1, 0, a0, b0, 1, b1, a1]);
    }
    (positions, indices)
}

/// The cosine and sine of a small angle by their series, so the corpus needs no libm.
fn cos_sin(a: f32) -> (f32, f32) {
    let a2 = a * a;
    let c = 1.0 - a2 / 2.0 + a2 * a2 / 24.0 - a2 * a2 * a2 / 720.0;
    let s = a * (1.0 - a2 / 6.0 + a2 * a2 / 120.0 - a2 * a2 * a2 / 5040.0);
    (c, s)
}

/// A building: a `w × h × d` block whose front and back carry a grid of recessed windows, each
/// a box set into the wall.
fn facade(w: f32, h: f32, d: f32) -> Mesh {
    let mut mesh = cube([0.0, 0.0, 0.0], [w, h, d]);
    let (cols, rows) = ((w / 2.5) as u32, (h / 3.0) as u32);
    for row in 0..rows {
        for col in 0..cols {
            let x = 0.6 + col as f32 * 2.5;
            let y = 0.8 + row as f32 * 3.0;
            for z in [-0.15, d - 0.05] {
                push_box(&mut mesh, [x, y, z], [x + 1.3, y + 1.6, z + 0.2]);
            }
        }
    }
    mesh
}

/// A terrain tile: an `n × n` grid `size` metres a side with heights from the corpus's noise.
fn terrain(size: f32, n: u32) -> Mesh {
    let mut positions = Vec::new();
    for z in 0..=n {
        for x in 0..=n {
            let i = z * (n + 1) + x;
            let h = 1.5 * noise(i, 3) + 0.5 * noise(i / 7, 11);
            positions.push([x as f32 * size / n as f32, h, z as f32 * size / n as f32]);
        }
    }
    let mut indices = Vec::new();
    for z in 0..n {
        for x in 0..n {
            let a = z * (n + 1) + x;
            let (b, c, d) = (a + 1, a + n + 1, a + n + 2);
            indices.extend([a, c, b, b, c, d]);
        }
    }
    (positions, indices)
}

/// A bush of `cards` crossed quads, each `size` metres, around +y: two-sided foliage.
fn foliage(size: f32, cards: u32) -> Mesh {
    let mut positions = Vec::new();
    let mut indices = Vec::new();
    let (c, s) = cos_sin(std::f32::consts::PI / cards as f32);
    let (mut x, mut z) = (size * 0.5, 0.0f32);
    for _ in 0..cards {
        let base = positions.len() as u32;
        positions.extend([[-x, 0.0, -z], [x, 0.0, z], [x, size, z], [-x, size, -z]]);
        indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        (x, z) = (x * c - z * s, x * s + z * c);
    }
    (positions, indices)
}

fn ir(name: &str, mesh: &Mesh) -> MeshIr {
    MeshIr {
        name: name.into(),
        positions: mesh.0.clone(),
        indices: mesh.1.clone(),
        ..MeshIr::default()
    }
}

/// What the scene cook makes of a mesh: normals generated, optimised, encoded.
fn cooked(name: &str, mesh: &Mesh) -> Vec<u8> {
    let mut ir = ir(name, mesh);
    ir.normals = euc_asset_pipeline::generate_normals(&ir.positions, &ir.indices);
    let (optimised, _) = optimize_mesh(&ir).unwrap();
    encode_cooked_mesh(&optimised).unwrap()
}

// ---------- GLB ----------

/// One mesh of a test scene.
struct Part {
    name: &'static str,
    mesh: Mesh,
    skinned: bool,
}

impl Part {
    fn new(name: &'static str, mesh: Mesh) -> Self {
        Self {
            name,
            mesh,
            skinned: false,
        }
    }
}

/// A GLB of `parts`, one node and one primitive each; a skinned part gets a joint and a skin.
fn glb(parts: &[Part]) -> Vec<u8> {
    let mut bin: Vec<u8> = Vec::new();
    let mut views = Vec::new();
    let mut accessors = Vec::new();
    let mut view = |bin: &mut Vec<u8>, bytes: &[u8]| -> usize {
        let offset = bin.len();
        bin.extend_from_slice(bytes);
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        views.push(format!(
            r#"{{"buffer":0,"byteOffset":{offset},"byteLength":{}}}"#,
            bytes.len()
        ));
        views.len() - 1
    };
    let mut meshes = Vec::new();
    let mut nodes = Vec::new();
    let mut skins = Vec::new();
    for part in parts {
        let (positions, indices) = &part.mesh;
        let f32s = |v: &[f32]| -> Vec<u8> { v.iter().flat_map(|x| x.to_le_bytes()).collect() };
        let flat: Vec<f32> = positions.iter().flatten().copied().collect();
        let lo = (0..3).map(|a| positions.iter().map(|p| p[a]).fold(f32::MAX, f32::min));
        let hi = (0..3).map(|a| positions.iter().map(|p| p[a]).fold(f32::MIN, f32::max));
        let v = view(&mut bin, &f32s(&flat));
        accessors.push(format!(
            r#"{{"bufferView":{v},"componentType":5126,"count":{},"type":"VEC3","min":{:?},"max":{:?}}}"#,
            positions.len(),
            lo.collect::<Vec<_>>(),
            hi.collect::<Vec<_>>()
        ));
        let position = accessors.len() - 1;
        let idx: Vec<u8> = indices.iter().flat_map(|i| i.to_le_bytes()).collect();
        let v = view(&mut bin, &idx);
        accessors.push(format!(
            r#"{{"bufferView":{v},"componentType":5125,"count":{},"type":"SCALAR"}}"#,
            indices.len()
        ));
        let index = accessors.len() - 1;
        let mut attributes = format!(r#""POSITION":{position}"#);
        if part.skinned {
            let joints: Vec<u8> = positions.iter().flat_map(|_| [0u8, 0, 0, 0]).collect();
            let v = view(&mut bin, &joints);
            accessors.push(format!(
                r#"{{"bufferView":{v},"componentType":5121,"count":{},"type":"VEC4"}}"#,
                positions.len()
            ));
            let j = accessors.len() - 1;
            let weights: Vec<f32> = positions
                .iter()
                .flat_map(|_| [1.0, 0.0, 0.0, 0.0])
                .collect();
            let v = view(&mut bin, &f32s(&weights));
            accessors.push(format!(
                r#"{{"bufferView":{v},"componentType":5126,"count":{},"type":"VEC4"}}"#,
                positions.len()
            ));
            let w = accessors.len() - 1;
            attributes.push_str(&format!(r#","JOINTS_0":{j},"WEIGHTS_0":{w}"#));
        }
        meshes.push(format!(
            r#"{{"name":"{}","primitives":[{{"attributes":{{{attributes}}},"indices":{index}}}]}}"#,
            part.name
        ));
        let mesh = meshes.len() - 1;
        if part.skinned {
            nodes.push(format!(r#"{{"name":"{}_joint"}}"#, part.name));
            let joint = nodes.len() - 1;
            skins.push(format!(r#"{{"joints":[{joint}]}}"#));
            nodes.push(format!(
                r#"{{"name":"{}","mesh":{mesh},"skin":{}}}"#,
                part.name,
                skins.len() - 1
            ));
        } else {
            nodes.push(format!(r#"{{"name":"{}","mesh":{mesh}}}"#, part.name));
        }
    }
    let roots: Vec<usize> = (0..nodes.len()).collect();
    let json = format!(
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":{roots:?}}}],
"buffers":[{{"byteLength":{}}}],"bufferViews":[{}],"accessors":[{}],"meshes":[{}],"nodes":[{}]{}}}"#,
        bin.len(),
        views.join(","),
        accessors.join(","),
        meshes.join(","),
        nodes.join(","),
        if skins.is_empty() {
            String::new()
        } else {
            format!(r#","skins":[{}]"#, skins.join(","))
        }
    );
    make_glb(json.as_bytes(), &bin)
}

// ---------- A project ----------

struct Project(PathBuf);

impl Project {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("euc-mesh-gi-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("content")).unwrap();
        Self(dir)
    }
    fn content(&self) -> PathBuf {
        self.0.join("content")
    }
    fn write(&self, path: &str, bytes: &[u8]) {
        let full = self.content().join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, bytes).unwrap();
    }
    /// Saves the project's lighting values (`config/lighting-gi.ron`).
    fn lighting(&self, values: &str) {
        let path = self.0.join(MeshGiSettings::CONFIG_PATH);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, format!("{{\n{values}\n}}\n")).unwrap();
    }
    /// A scene's sidecar with these importer settings.
    fn meta(&self, path: &str, settings: &[(&str, SettingValue)]) {
        let mut importer = ImporterMeta {
            name: "gltf".into(),
            version: euc_asset_pipeline::GLTF_IMPORTER_VERSION,
            ..Default::default()
        };
        for (key, value) in settings {
            importer.settings.insert((*key).into(), value.clone());
        }
        // The sidecar's own id when it has one, so the scene keeps its sub-assets' ids.
        let meta_path = self.content().join(format!("{path}.meta"));
        let id = std::fs::read_to_string(&meta_path)
            .ok()
            .map(|text| MetaFile::parse(&text, path).unwrap().id)
            .unwrap_or_else(|| AssetId::from_path(path));
        MetaFile::new(id, types::SCENE, importer)
            .write(&meta_path)
            .unwrap();
    }
    fn cooker(&self) -> Cooker {
        let settings = PipelineSettings {
            local_parallelism: 2,
            ddc_local_max_gb: 1,
            ..PipelineSettings::default()
        };
        let mut cooker = Cooker::with_settings(&self.0, &self.content(), settings).unwrap();
        cooker.add_mesh_processor(Box::new(MeshGiProcessor::load(&self.0).unwrap()));
        cooker
    }
    fn db(&self) -> AssetDb {
        AssetDb::open(&self.content(), DbSettings::default()).unwrap()
    }
    fn cook(&self, cooker: &Cooker) -> CookReport {
        let report = cooker
            .cook(
                &mut self.db(),
                &CookTarget::editor(),
                CookMode::Development,
                None,
            )
            .unwrap();
        for source in &report.sources {
            assert!(
                source.error.is_none(),
                "{}: {:?}",
                source.path,
                source.error
            );
        }
        report
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(s: &str) -> SettingValue {
    SettingValue::Text(s.into())
}

/// The artifact of `source` at `sub_path`.
fn sub<'a>(report: &'a CookReport, source: &str, sub_path: &str) -> Option<&'a Artifact> {
    report
        .sources
        .iter()
        .find(|s| s.path == source)
        .unwrap()
        .artifacts
        .iter()
        .find(|a| a.sub_path.as_deref() == Some(sub_path))
}

fn small_scenes(project: &Project) {
    project.write(
        "props/crate.glb",
        &glb(&[
            Part::new("crate", cube([-0.5, 0.0, -0.5], [0.5, 1.0, 0.5])),
            Part::new("ball", icosphere(0.4, 2, 0.0)),
        ]),
    );
    project.write(
        "props/barrel.glb",
        &glb(&[Part::new("barrel", cylinder(0.4, 1.1, 16))]),
    );
}

fn runner(dir: &std::path::Path) -> StepRunner {
    StepRunner::new(Arc::new(DerivedDataCache::open(dir, 1 << 30).unwrap()))
}

// ---------- The cook ----------

#[test]
fn every_static_mesh_of_a_cook_carries_a_field_and_cards() {
    let project = Project::new("every");
    small_scenes(&project);
    let report = project.cook(&project.cooker());
    let processor = MeshGiProcessor::default();
    let asset = MeshGiAssetSettings::default();
    let scratch = project.0.join("bakers");
    let bakers = runner(&scratch);
    let mut meshes = 0;
    for source in &report.sources {
        for mesh in source.artifacts.iter().filter(|a| a.type_id == types::MESH) {
            meshes += 1;
            let sdf = sub(&report, &source.path, &format!("sdf/{}", mesh.name))
                .unwrap_or_else(|| panic!("{} {} has no field", source.path, mesh.name));
            let cards = sub(&report, &source.path, &format!("cards/{}", mesh.name))
                .unwrap_or_else(|| panic!("{} {} has no cards", source.path, mesh.name));
            assert_eq!(sdf.type_id, MESH_SDF_TYPE);
            assert_eq!(cards.type_id, MESH_CARDS_TYPE);
            assert_eq!(
                sdf.id,
                AssetId::derive(source.id, &format!("sdf/{}", mesh.name))
            );
            assert_eq!(
                cards.id,
                AssetId::derive(source.id, &format!("cards/{}", mesh.name))
            );
            // The bakers' own output for the mesh's cooked bytes at the project defaults.
            let want_sdf = MeshSdfBaker { runner: &bakers }
                .bake(&mesh.bytes, &processor.sdf_settings(&asset))
                .unwrap();
            let want_cards = SurfaceCardBaker { runner: &bakers }
                .bake(&mesh.bytes, &processor.card_settings(&asset))
                .unwrap();
            assert_eq!(sdf.bytes, want_sdf.bytes, "{}", mesh.name);
            assert_eq!(cards.bytes, want_cards.bytes, "{}", mesh.name);
            let field = MeshSdf::from_bytes(&sdf.bytes).unwrap();
            assert!(!field.two_sided && field.brick_count() > 0);
            assert!(!MeshCards::from_bytes(&cards.bytes)
                .unwrap()
                .cards
                .is_empty());
        }
    }
    assert_eq!(meshes, 3);
    // A playtest cook packages them with everything else.
    let out = project.0.join("cooked");
    let packaged = project
        .cooker()
        .cook(
            &mut project.db(),
            &CookTarget::editor(),
            CookMode::Playtest,
            Some(&out),
        )
        .unwrap();
    let package = packaged.package.clone().expect("a package");
    assert!(package.exists());
    assert_eq!(
        packaged
            .artifacts()
            .filter(|a| a.type_id == MESH_SDF_TYPE || a.type_id == MESH_CARDS_TYPE)
            .count(),
        6
    );
}

#[test]
fn opted_out_and_dynamic_meshes_get_none() {
    let project = Project::new("none");
    let mut skinned = Part::new("arm", cube([0.0; 3], [0.2, 1.0, 0.2]));
    skinned.skinned = true;
    project.write(
        "chars/hero.glb",
        &glb(&[skinned, Part::new("helmet", icosphere(0.25, 1, 0.0))]),
    );
    project.write(
        "props/door.glb",
        &glb(&[Part::new("door", cube([0.0; 3], [1.0, 2.0, 0.1]))]),
    );
    project.meta("props/door.glb", &[("gi_mesh", text("off"))]);
    let report = project.cook(&project.cooker());
    let gi = |source: &str| -> Vec<String> {
        report
            .sources
            .iter()
            .find(|s| s.path == source)
            .unwrap()
            .artifacts
            .iter()
            .filter(|a| a.type_id == MESH_SDF_TYPE || a.type_id == MESH_CARDS_TYPE)
            .filter_map(|a| a.sub_path.clone())
            .collect()
    };
    // The skinned mesh gets none; the scene's static mesh does. (The glTF importer reads no
    // blend shapes, so a morphing mesh is checked on the processor below.)
    assert_eq!(gi("chars/hero.glb"), ["sdf/helmet", "cards/helmet"]);
    assert!(gi("props/door.glb").is_empty());

    // The project turns the cook off: nothing for any mesh.
    project.lighting(&format!("    \"{}\": false,", mesh_gi_keys::MESH_COOK));
    let off = project.cooker();
    let report = project.cook(&off);
    assert!(report
        .artifacts()
        .all(|a| a.type_id != MESH_SDF_TYPE && a.type_id != MESH_CARDS_TYPE));
}

#[test]
fn two_sided_and_density_settings_reach_the_bakers() {
    let project = Project::new("settings");
    project.write(
        "plants/bush.glb",
        &glb(&[Part::new("bush", foliage(1.0, 3))]),
    );
    project.write(
        "props/crate.glb",
        &glb(&[Part::new("crate", cube([0.0; 3], [1.0, 1.0, 1.0]))]),
    );
    project.meta("plants/bush.glb", &[("gi_mesh", text("two_sided"))]);
    project.meta(
        "props/crate.glb",
        &[("gi_voxels_per_m", SettingValue::Float(24.0))],
    );
    project.lighting(&format!(
        "    \"{}\": 32,\n    \"{}\": 8.0,",
        mesh_gi_keys::SDF_MAX_RESOLUTION,
        mesh_gi_keys::CARD_TEXELS_PER_M
    ));
    let report = project.cook(&project.cooker());
    let bush =
        MeshSdf::from_bytes(&sub(&report, "plants/bush.glb", "sdf/bush").unwrap().bytes).unwrap();
    assert!(bush.two_sided);
    let cards =
        MeshCards::from_bytes(&sub(&report, "plants/bush.glb", "cards/bush").unwrap().bytes)
            .unwrap();
    // Each quad's back is a surface too: cards face both ways.
    assert!(cards.cards.len() >= 4, "{:?}", cards.cards);
    // 24 a metre on a 1 m crate: 24 cells, under the project's cap of 32.
    let crate_sdf =
        MeshSdf::from_bytes(&sub(&report, "props/crate.glb", "sdf/crate").unwrap().bytes).unwrap();
    let side = crate_sdf.mesh_max[0] - crate_sdf.mesh_min[0];
    assert!(
        (crate_sdf.voxel - side / 24.0).abs() < 1e-6,
        "{}",
        crate_sdf.voxel
    );
    // 8 texels a metre on a 1 m side: 8 texels.
    let crate_cards = MeshCards::from_bytes(
        &sub(&report, "props/crate.glb", "cards/crate")
            .unwrap()
            .bytes,
    )
    .unwrap();
    assert!(crate_cards
        .cards
        .iter()
        .all(|c| c.resolution_log2 == [3, 3]));
}

#[test]
fn the_mesh_cook_is_deterministic_and_cached() {
    let project = Project::new("cached");
    small_scenes(&project);
    let cooker = project.cooker();
    let first = project.cook(&cooker);
    let gi = |r: &CookReport| -> Vec<(AssetId, Vec<u8>, bool)> {
        r.artifacts()
            .filter(|a| a.type_id == MESH_SDF_TYPE || a.type_id == MESH_CARDS_TYPE)
            .map(|a| (a.id, a.bytes.clone(), a.cache_hit))
            .collect()
    };
    assert_eq!(gi(&first).len(), 6);
    // A second cook: every field and card set from the cache, the same bytes.
    let second = project.cook(&cooker);
    assert!(gi(&second).iter().all(|(_, _, hit)| *hit));
    let bytes = |v: Vec<(AssetId, Vec<u8>, bool)>| -> Vec<(AssetId, Vec<u8>)> {
        v.into_iter().map(|(id, b, _)| (id, b)).collect()
    };
    assert_eq!(bytes(gi(&first)), bytes(gi(&second)));
    // Cooked twice past the cache, on one thread and on several: the same artifacts.
    let double = cooker
        .double_cook(&mut project.db(), &CookTarget::editor())
        .unwrap();
    assert!(double.ok(), "{:?}", double.lines());
    // Another project's cache, the same bytes.
    let other = Project::new("cached-other");
    small_scenes(&other);
    let sorted = |v: Vec<(AssetId, Vec<u8>, bool)>| -> Vec<Vec<u8>> {
        let mut out: Vec<Vec<u8>> = v.into_iter().map(|(_, b, _)| b).collect();
        out.sort();
        out
    };
    assert_eq!(sorted(gi(&other.cook(&other.cooker()))), sorted(gi(&first)));

    // A changed importer setting recooks the scene; its unchanged mesh's field and cards come
    // from the steps' cache, so the cook stats show hits, and the bytes are the same.
    project.meta("props/barrel.glb", &[("collision", text("hull"))]);
    let before = cooker.ddc().stats();
    let third = project.cook(&cooker);
    let barrel = |r: &CookReport| -> Vec<(AssetId, Vec<u8>)> {
        bytes(
            r.sources
                .iter()
                .filter(|s| s.path == "props/barrel.glb")
                .flat_map(|s| s.artifacts.iter())
                .filter(|a| a.type_id == MESH_SDF_TYPE || a.type_id == MESH_CARDS_TYPE)
                .map(|a| (a.id, a.bytes.clone(), a.cache_hit))
                .collect(),
        )
    };
    assert_eq!(barrel(&third), barrel(&first));
    assert!(third
        .artifacts()
        .any(|a| a.type_id == types::COLLIDER && !a.cache_hit));
    let after = cooker.ddc().stats().since(&before);
    assert!(after.hits >= 2, "{after:?}");

    // A changed project density changes the fields.
    project.lighting(&format!(
        "    \"{}\": 16.0,",
        mesh_gi_keys::SDF_VOXELS_PER_M
    ));
    let denser = project.cook(&project.cooker());
    let field = |r: &CookReport| {
        sub(r, "props/barrel.glb", "sdf/barrel")
            .unwrap()
            .bytes
            .clone()
    };
    assert_ne!(field(&denser), field(&first));
    let cards = |r: &CookReport| {
        sub(r, "props/barrel.glb", "cards/barrel")
            .unwrap()
            .bytes
            .clone()
    };
    assert_eq!(cards(&denser), cards(&first));
}

#[test]
fn bad_settings_are_refused() {
    let importer = |key: &str, value: SettingValue| {
        let mut meta = ImporterMeta::default();
        meta.settings.insert(key.into(), value);
        MeshGiAssetSettings::from_importer(&meta)
    };
    assert_eq!(
        importer("gi_mesh", text("two_sided")).unwrap().mode,
        MeshGiMode::TwoSided
    );
    assert_eq!(
        importer("gi_mesh", text("auto")).unwrap(),
        MeshGiAssetSettings::default()
    );
    assert!(importer("gi_mesh", text("sometimes")).is_err());
    assert!(importer("gi_mesh", SettingValue::Bool(true)).is_err());
    assert!(importer("gi_voxels_per_m", SettingValue::Float(0.5)).is_err());
    assert!(importer("gi_voxels_per_m", SettingValue::Float(65.0)).is_err());
    assert!(importer("gi_voxels_per_m", text("8")).is_err());
    // A bad setting fails the scene's cook, naming it.
    let project = Project::new("bad");
    project.write(
        "props/crate.glb",
        &glb(&[Part::new("crate", cube([0.0; 3], [1.0; 3]))]),
    );
    project.meta("props/crate.glb", &[("gi_mesh", text("sometimes"))]);
    let report = project
        .cooker()
        .cook(
            &mut project.db(),
            &CookTarget::editor(),
            CookMode::Development,
            None,
        )
        .unwrap();
    let error = report.sources[0].error.as_deref().unwrap_or_default();
    assert!(error.contains("gi_mesh"), "{error}");
}

#[test]
fn project_settings_load_and_clamp() {
    let project = Project::new("project");
    assert_eq!(
        MeshGiSettings::load(&project.0).unwrap(),
        MeshGiSettings::default()
    );
    project.lighting(&format!(
        "    \"{}\": false,\n    \"{}\": 1000.0,\n    \"{}\": 4,\n    \"{}\": 0.0,\n    \"r.gi.method\": \"sdf\",",
        mesh_gi_keys::MESH_COOK,
        mesh_gi_keys::SDF_VOXELS_PER_M,
        mesh_gi_keys::SDF_MAX_RESOLUTION,
        mesh_gi_keys::CARD_TEXELS_PER_M
    ));
    let settings = MeshGiSettings::load(&project.0).unwrap();
    assert_eq!(
        settings,
        MeshGiSettings {
            enabled: false,
            sdf_voxels_per_m: 64.0,
            sdf_max_resolution: 8,
            card_texels_per_m: 1.0,
        }
    );
    // Every setting is in the processor's key: a cook with other values recooks scenes.
    let keys: Vec<Vec<u8>> = [
        MeshGiSettings::default(),
        MeshGiSettings {
            sdf_voxels_per_m: 9.0,
            ..MeshGiSettings::default()
        },
        MeshGiSettings {
            sdf_max_resolution: 32,
            ..MeshGiSettings::default()
        },
        MeshGiSettings {
            card_texels_per_m: 8.0,
            ..MeshGiSettings::default()
        },
        settings,
    ]
    .iter()
    .map(|s| MeshGiProcessor::new(*s).key())
    .collect();
    for (i, a) in keys.iter().enumerate() {
        for b in &keys[i + 1..] {
            assert_ne!(a, b);
        }
    }
    project.lighting("not ron (");
    assert!(MeshGiSettings::load(&project.0).is_err());
}

#[test]
fn degenerate_meshes_are_skipped_with_a_warning() {
    let flat = (
        vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]],
        vec![0, 1, 2],
    );
    let bytes = cooked("line", &flat);
    let dir = std::env::temp_dir().join(format!("euc-mesh-gi-flat-{}", std::process::id()));
    let steps = runner(&dir);
    let ctx = MeshProcessorCtx::new(&steps, false);
    let mesh = ir("line", &flat);
    let importer = ImporterMeta::default();
    let out = MeshGiProcessor::default()
        .process(
            &ctx,
            &MeshProcessorInput {
                mesh: &mesh,
                cooked: &bytes,
                importer: &importer,
            },
        )
        .unwrap();
    assert!(out.is_empty());
    assert_eq!(ctx.take_warnings().len(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

// ---------- Size ----------

/// Engine-made meshes that stand for what a game cooks, smallest first. No game content: each
/// is generated here.
fn corpus(dense: bool) -> Vec<(&'static str, Mesh, bool)> {
    let mut out = vec![
        ("crate", cube([0.0; 3], [1.0; 3]), false),
        ("foliage", foliage(1.2, 3), true),
        ("barrel", cylinder(0.4, 1.1, 24), false),
        ("sphere", icosphere(0.5, 3, 0.0), false),
        ("rock", icosphere(1.0, 4, 0.12), false),
        ("pillar", cylinder(0.3, 4.0, 64), false),
    ];
    if dense {
        out.extend([
            ("terrain_tile", terrain(64.0, 128), false),
            ("building", facade(20.0, 30.0, 12.0), false),
            ("rock_dense", icosphere(1.0, 6, 0.12), false),
            ("statue", icosphere(1.5, 7, 0.06), false),
        ]);
    }
    out
}

/// One mesh of the corpus: its name, triangles, and the cooked mesh's, field's and cards'
/// bytes.
struct Row {
    name: &'static str,
    triangles: usize,
    mesh: Vec<u8>,
    field: Vec<u8>,
    cards: Vec<u8>,
}

fn measure(corpus: &[(&'static str, Mesh, bool)]) -> Vec<Row> {
    let processor = MeshGiProcessor::default();
    corpus
        .iter()
        .map(|(name, mesh, two_sided)| {
            let bytes = cooked(name, mesh);
            let decoded = decode_cooked_mesh(&bytes).unwrap();
            let asset = MeshGiAssetSettings {
                mode: if *two_sided {
                    MeshGiMode::TwoSided
                } else {
                    MeshGiMode::Auto
                },
                voxels_per_m: None,
            };
            let sdf = bake_mesh_sdf(
                &decoded.positions,
                &decoded.indices,
                &processor.sdf_settings(&asset),
            )
            .unwrap();
            let field = sdf.to_bytes();
            // The stored field reads back as the field the bake made (LGT-49).
            assert_eq!(MeshSdf::from_bytes(&field).unwrap(), sdf, "{name}");
            let cards = place_surface_cards(
                &decoded.positions,
                &decoded.indices,
                &processor.card_settings(&asset),
            )
            .unwrap();
            Row {
                name,
                triangles: mesh.1.len() / 3,
                mesh: bytes,
                field,
                cards: cards.to_bytes(),
            }
        })
        .collect()
}

/// A package block's alignment and largest size, and the cook's default `io.zstd_level`
/// (`euc_io::package`).
const BLOCK_ALIGN: usize = 4096;
const MAX_BLOCK: usize = 64 * 1024;
const PACKAGE_ZSTD_LEVEL: u8 = 9;

/// The bytes a package stores for an asset, by its writer's rule: blocks of at most 64 KiB,
/// each a zstd frame at the default level when that saves at least one 4 KiB unit and raw
/// otherwise. Returns the stored bytes and the same padded to 4 KiB a block.
fn stored(bytes: &[u8]) -> (usize, usize) {
    let align = |n: usize| n.div_ceil(BLOCK_ALIGN) * BLOCK_ALIGN;
    let (mut total, mut padded) = (0, 0);
    let mut frame = Vec::new();
    for block in bytes.chunks(MAX_BLOCK) {
        frame.clear();
        euc_compress::compress_zstd(block, PACKAGE_ZSTD_LEVEL, None, &mut frame).unwrap();
        let n = if align(frame.len()) < align(block.len()) {
            frame.len()
        } else {
            block.len()
        };
        total += n;
        padded += align(n);
    }
    (total, padded)
}

/// Prints the corpus and returns the fields' and cards' bytes over the meshes', in percent, as
/// a package stores both (the budget row's measure, LGT-49), and the mean of each mesh's own
/// share of raw bytes. The raw and padded shares are printed for information.
fn report(rows: &[Row]) -> (f64, f64) {
    println!(
        "mesh            triangles   mesh B  field B  cards B  stored mesh/field+cards B  share"
    );
    let (mut raw, mut st, mut pad) = ([0usize; 2], [0usize; 2], [0usize; 2]);
    let mut shares = 0.0f64;
    for r in rows {
        let (ms, mp) = stored(&r.mesh);
        let (fs, fp) = stored(&r.field);
        let (cs, cp) = stored(&r.cards);
        let share = (fs + cs) as f64 / ms as f64 * 100.0;
        println!(
            "{:<14} {:>10} {:>8} {:>8} {:>8} {:>12} {:>12} {share:>6.1}%",
            r.name,
            r.triangles,
            r.mesh.len(),
            r.field.len(),
            r.cards.len(),
            ms,
            fs + cs,
        );
        raw[0] += r.mesh.len();
        raw[1] += r.field.len() + r.cards.len();
        st[0] += ms;
        st[1] += fs + cs;
        pad[0] += mp;
        pad[1] += fp + cp;
        shares += (r.field.len() + r.cards.len()) as f64 / r.mesh.len() as f64 * 100.0;
    }
    let pct = |p: [usize; 2]| p[1] as f64 / p[0] as f64 * 100.0;
    let total = pct(st);
    let mean = shares / rows.len() as f64;
    println!(
        "all, as a package stores them (zstd {PACKAGE_ZSTD_LEVEL}, the writer's rule): meshes {} B, fields and cards {} B, {total:.2}%",
        st[0], st[1]
    );
    println!(
        "for information: raw {:.2}% ({} B over {} B), padded to 4 KiB blocks {:.2}%; mean raw share {mean:.1}%",
        pct(raw),
        raw[1],
        raw[0],
        pct(pad)
    );
    (total, mean)
}

#[test]
fn the_corpus_cooks_and_reports_its_size() {
    // The small meshes only: the dense ones take seconds each without optimisation, and the
    // bench below measures them.
    let rows = measure(&corpus(false));
    let (total, mean) = report(&rows);
    for r in &rows {
        assert!(
            !r.mesh.is_empty() && !r.field.is_empty() && !r.cards.is_empty(),
            "{}",
            r.name
        );
    }
    assert!(total > 0.0 && mean > 0.0);
}

/// The budget row "Mesh fields and cards size": the bytes of every field and card set of the
/// corpus over its cooked meshes', both as a package stores them, at the project defaults. The
/// perf gate runs it.
#[test]
#[ignore = "budget benchmark: run with --ignored in release"]
fn bench_mesh_gi_size() {
    let _alone = euc_verify_harness::bench::exclusive();
    let rows = measure(&corpus(true));
    let (total, _) = report(&rows);
    euc_verify_harness::bench::record("euc_lighting::bench_mesh_gi_size", "%", &[total]);
}

#[test]
fn the_processor_runs_the_bakers_steps() {
    // Fresh (the double cook) and cached runs give the same bytes.
    let mesh = icosphere(0.5, 2, 0.0);
    let bytes = cooked("ball", &mesh);
    let decoded_ir = ir("ball", &mesh);
    let dir = std::env::temp_dir().join(format!("euc-mesh-gi-fresh-{}", std::process::id()));
    let steps = runner(&dir);
    let importer = ImporterMeta::default();
    let input = MeshProcessorInput {
        mesh: &decoded_ir,
        cooked: &bytes,
        importer: &importer,
    };
    let processor = MeshGiProcessor::default();
    let cached = processor
        .process(&MeshProcessorCtx::new(&steps, false), &input)
        .unwrap();
    let fresh = processor
        .process(&MeshProcessorCtx::new(&steps, true), &input)
        .unwrap();
    assert_eq!(cached, fresh);
    assert_eq!(cached.len(), 2);
    // A mesh with blend shapes, or with joints, is not static: nothing.
    let ctx = MeshProcessorCtx::new(&steps, false);
    let mut morphing = decoded_ir.clone();
    morphing
        .morph_targets
        .push(euc_asset_pipeline::MorphTargetIr {
            name: "smile".into(),
            deltas: vec![[0.0, 0.1, 0.0]; morphing.positions.len()],
            normal_deltas: Vec::new(),
        });
    let mut skinned = decoded_ir.clone();
    skinned.joints = vec![[0; 4]; skinned.positions.len()];
    skinned.weights = vec![[1.0, 0.0, 0.0, 0.0]; skinned.positions.len()];
    for mesh in [&morphing, &skinned] {
        let input = MeshProcessorInput {
            mesh,
            cooked: &bytes,
            importer: &importer,
        };
        assert!(processor.process(&ctx, &input).unwrap().is_empty());
    }
    assert!(ctx.take_warnings().is_empty());
    let _ = std::fs::remove_dir_all(dir);
}
