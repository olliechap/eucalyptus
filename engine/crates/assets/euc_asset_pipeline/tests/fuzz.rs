//! VER-07: fuzz targets for this crate's cooked-record readers (`euc_verify_harness::fuzz`).
//! One test, so the counting allocator measures one input at a time. `cargo test` runs a short
//! smoke; the nightly `xtask fuzz` runs each target for longer with a new seed. The importers
//! (PNG, EXR, JPEG, KTX2, WAV, glTF, OBJ, FBX, sprite sheets) have their own mutation runs in
//! `tests/robustness.rs`.

use euc_asset_db::AssetId;
use euc_asset_pipeline::audio_cook::{
    cook_sound, AudioCodecChoice, AudioCookSettings, OpusCookSettings,
};
use euc_asset_pipeline::cook::{encode_material, encode_skeleton};
use euc_asset_pipeline::ir::{
    AlphaMode, AnimChannelIr, AnimPath, Interpolation, JointIr, NodeIr, SceneTexture, Submesh,
    TextureRef, TextureSource, Transform,
};
use euc_asset_pipeline::wire::Writer;
use euc_asset_pipeline::{
    compress_clip, decode_audio, decode_cooked_mesh, decode_cooked_mesh_with_meshlets,
    decode_material, decode_skeleton, encode_cooked_mesh_with, placeholder_material,
    placeholder_mesh, placeholder_scene, AnimSettings, AnimationIr, CompressedClip, CookedScene,
    CookedSceneTexture, ImportedMesh, MaterialIr, MeshIr, MorphTargetIr, PcmWav, Pixels, SceneIr,
    SkeletonIr, TextureIr, TextureUsage,
};
use euc_memory::CountingAllocator;
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};

#[path = "fuzz_support/physics_format.rs"]
mod physics_format;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

fn id(n: u8) -> AssetId {
    AssetId::from_bytes([n; 16])
}

/// A skinned triangle with every optional stream and a morph target.
fn skinned_triangle() -> MeshIr {
    MeshIr {
        name: "tri".into(),
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.5]],
        normals: vec![[0.0, 0.0, 1.0]; 3],
        tangents: vec![[1.0, 0.0, 0.0, 1.0]; 3],
        uv0: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
        uv1: vec![[0.5, 0.5]; 3],
        colors: vec![[1.0, 0.5, 0.25, 1.0]; 3],
        joints: vec![[0, 1, 0, 0], [1, 0, 0, 0], [0, 0, 0, 0]],
        weights: vec![
            [0.75, 0.25, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
        ],
        indices: vec![0, 1, 2],
        submeshes: vec![Submesh {
            first_index: 0,
            index_count: 3,
            material: Some(0),
        }],
        morph_targets: vec![MorphTargetIr {
            name: "smile".into(),
            deltas: vec![[0.0, 0.1, 0.0], [0.0, 0.0, 0.0], [-0.2, 0.0, 0.05]],
            normal_deltas: Vec::new(),
        }],
        lightmap_resolution: 0,
    }
}

fn encode_mesh(mesh: &MeshIr, meshlets: Option<&euc_asset_pipeline::Meshlets>) -> Vec<u8> {
    encode_cooked_mesh_with(mesh, meshlets).expect("a decoded mesh encodes")
}

/// A cooked mesh with its meshlets where this build can make them (`cfg(mesh)`), else without.
fn cooked_mesh(mesh: &MeshIr) -> Result<Vec<u8>, euc_asset_pipeline::AssetError> {
    #[cfg(mesh)]
    return euc_asset_pipeline::encode_cooked_mesh(mesh);
    #[cfg(not(mesh))]
    return encode_cooked_mesh_with(mesh, None);
}

fn meshes() -> Vec<Vec<u8>> {
    vec![
        encode_cooked_mesh_with(&MeshIr::default(), None).unwrap(),
        cooked_mesh(&placeholder_mesh()).unwrap(),
        encode_cooked_mesh_with(&placeholder_mesh(), None).unwrap(),
        cooked_mesh(&skinned_triangle()).unwrap(),
        // Version 4: its second UV set is a lightmap's (LGT-71).
        cooked_mesh(&MeshIr {
            lightmap_resolution: 64,
            ..skinned_triangle()
        })
        .unwrap(),
    ]
}

fn walk() -> AnimationIr {
    let times: Vec<f32> = (0..=8).map(|i| i as f32 * 0.125).collect();
    AnimationIr {
        name: "walk".into(),
        duration: 1.0,
        channels: vec![
            AnimChannelIr {
                node: 3,
                path: AnimPath::Translation,
                interpolation: Interpolation::Linear,
                values: times.iter().flat_map(|t| [t * 2.0, 1.5, -t]).collect(),
                times: times.clone(),
                components: 3,
            },
            AnimChannelIr {
                node: 4,
                path: AnimPath::Rotation,
                interpolation: Interpolation::Linear,
                values: times
                    .iter()
                    .flat_map(|t| [0.0, (t * 0.8).sin(), 0.0, (t * 0.8).cos()])
                    .collect(),
                times,
                components: 4,
            },
            AnimChannelIr {
                node: 4,
                path: AnimPath::Scale,
                interpolation: Interpolation::Step,
                times: vec![0.0],
                values: vec![1.0, 1.0, 1.0],
                components: 3,
            },
        ],
    }
}

fn clips() -> Vec<Vec<u8>> {
    let settings = AnimSettings::default();
    let empty = AnimationIr {
        name: String::new(),
        duration: 0.0,
        channels: Vec::new(),
    };
    let coarse = AnimSettings {
        sample_rate: 10.0,
        translation_tolerance: 0.05,
        ..settings
    };
    vec![
        compress_clip(&empty, &settings).unwrap().encode(),
        compress_clip(&walk(), &settings).unwrap().encode(),
        compress_clip(&walk(), &coarse).unwrap().encode(),
    ]
}

fn skeleton() -> SkeletonIr {
    let identity = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    SkeletonIr {
        name: "rig".into(),
        joints: vec![
            JointIr {
                name: "hip".into(),
                parent: None,
                rest: Transform::IDENTITY,
                node: 1,
            },
            JointIr {
                name: "knee".into(),
                parent: Some(0),
                rest: Transform {
                    translation: [0.0, -0.5, 0.0],
                    ..Transform::IDENTITY
                },
                node: 2,
            },
        ],
        inverse_bind: vec![identity; 2],
    }
}

fn node(name: &str, parent: Option<u32>, children: Vec<u32>, mesh: Option<u32>) -> NodeIr {
    NodeIr {
        name: name.into(),
        parent,
        children,
        transform: Transform::IDENTITY,
        mesh,
        skin: None,
    }
}

/// A scene with every part: two nodes, a skinned mesh, textures embedded and external, a
/// skeleton and a clip.
fn rich_scene() -> SceneIr {
    let mut nodes = vec![
        node("root", None, vec![1], None),
        node("body", Some(0), Vec::new(), Some(0)),
    ];
    nodes[1].skin = Some(0);
    SceneIr {
        name: "rich".into(),
        nodes,
        roots: vec![0],
        meshes: vec![skinned_triangle()],
        materials: vec![MaterialIr {
            base_color_texture: Some(TextureRef {
                texture: 0,
                uv_set: 0,
            }),
            alpha_mode: AlphaMode::Mask(0.5),
            ..placeholder_material()
        }],
        textures: vec![
            SceneTexture {
                name: "albedo".into(),
                source: TextureSource::Embedded(TextureIr {
                    name: "albedo".into(),
                    width: 1,
                    height: 1,
                    pixels: Pixels::Rgba8(vec![1, 2, 3, 4]),
                    srgb: true,
                }),
                usage: TextureUsage::Color,
            },
            SceneTexture {
                name: "sky".into(),
                source: TextureSource::Embedded(TextureIr {
                    name: "sky".into(),
                    width: 1,
                    height: 1,
                    pixels: Pixels::RgbaF32(vec![0.5, 1.0, 2.0, 1.0]),
                    srgb: false,
                }),
                usage: TextureUsage::Linear,
            },
            SceneTexture {
                name: "normal".into(),
                source: TextureSource::External("tex/normal.png".into()),
                usage: TextureUsage::Normal,
            },
        ],
        skins: vec![skeleton()],
        animations: vec![walk()],
        references: vec!["tex/normal.png".into()],
        warnings: vec!["a warning".into()],
    }
}

fn scene_irs() -> Vec<Vec<u8>> {
    vec![
        SceneIr::default().encode(),
        placeholder_scene("box").encode(),
        rich_scene().encode(),
    ]
}

fn cooked_scenes() -> Vec<Vec<u8>> {
    let empty = CookedScene {
        name: String::new(),
        nodes: Vec::new(),
        roots: Vec::new(),
        meshes: Vec::new(),
        materials: Vec::new(),
        textures: Vec::new(),
        skins: Vec::new(),
        animations: Vec::new(),
    };
    let mut nodes = vec![
        node("root", None, vec![1, 2], None),
        node("a", Some(0), Vec::new(), Some(0)),
        node("b", Some(0), Vec::new(), Some(1)),
    ];
    nodes[2].skin = Some(0);
    let rich = CookedScene {
        name: "town".into(),
        nodes,
        roots: vec![0],
        meshes: vec![id(1), id(2)],
        materials: vec![id(3)],
        textures: vec![
            CookedSceneTexture {
                name: "albedo".into(),
                usage: TextureUsage::Color,
                id: id(4),
                external: None,
            },
            CookedSceneTexture {
                name: "far".into(),
                usage: TextureUsage::Pixel,
                id: AssetId::NONE,
                external: Some("tex/far.png".into()),
            },
        ],
        skins: vec![id(5)],
        animations: vec![id(6), id(7)],
    };
    vec![empty.encode(), rich.encode()]
}

/// The texture ids a material is decoded against, as a scene lists them.
fn material_textures() -> Vec<AssetId> {
    vec![id(10), id(11), id(12)]
}

fn materials() -> Vec<Vec<u8>> {
    let textures = material_textures();
    let slot = |texture, uv_set| Some(TextureRef { texture, uv_set });
    let full = MaterialIr {
        name: "brick".into(),
        base_color_texture: slot(0, 0),
        metallic_roughness_texture: slot(1, 1),
        normal_texture: slot(2, 0),
        occlusion_texture: slot(1, 0),
        emissive_texture: slot(0, 1),
        alpha_mode: AlphaMode::Mask(0.25),
        double_sided: true,
        ..placeholder_material()
    };
    let blend = MaterialIr {
        alpha_mode: AlphaMode::Blend,
        ..placeholder_material()
    };
    vec![
        encode_material(&placeholder_material(), &[]),
        encode_material(&full, &textures),
        encode_material(&blend, &textures),
    ]
}

fn skeletons() -> Vec<Vec<u8>> {
    let no_binds = SkeletonIr {
        inverse_bind: Vec::new(),
        ..skeleton()
    };
    vec![
        encode_skeleton(&SkeletonIr::default()),
        encode_skeleton(&skeleton()),
        encode_skeleton(&no_binds),
    ]
}

/// A cooked `MAUD` record, as packages cooked before APIPE-08 hold: 0 is PCM16, 1 is f32.
fn maud(format: u8, channels: u16, data: &[u8]) -> Vec<u8> {
    let mut w = Writer::with_magic(b"MAUD", 1);
    w.u32(22_050);
    w.u16(channels);
    w.u8(format);
    w.blob(data);
    w.finish()
}

fn sounds() -> Vec<Vec<u8>> {
    let wav = PcmWav {
        sample_rate: 22_050,
        channels: 2,
        samples: (0..96).map(|i| ((i as f32) * 0.3).sin() * 0.5).collect(),
    };
    let cook = |codec| {
        let settings = AudioCookSettings {
            codec,
            ..AudioCookSettings::default()
        };
        cook_sound(&wav, &settings, &OpusCookSettings::default()).unwrap()
    };
    let floats: Vec<u8> = [0.25f32, -0.5, 1.0, 0.0]
        .iter()
        .flat_map(|s| s.to_le_bytes())
        .collect();
    vec![
        cook(AudioCodecChoice::Pcm16),
        cook(AudioCodecChoice::ImaAdpcm),
        maud(0, 1, &[0, 0, 0x10, 0x20, 0xff, 0x7f]),
        maud(1, 2, &floats),
        maud(0, 1, &[]),
    ]
}

fn imported_meshes() -> Vec<Vec<u8>> {
    let empty = ImportedMesh {
        name: String::new(),
        positions: Vec::new(),
        indices: Vec::new(),
    };
    let tri = ImportedMesh {
        name: "tri".into(),
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        indices: vec![0, 1, 2],
    };
    vec![empty.to_bytes(), tri.to_bytes()]
}

#[test]
fn fuzz_decoders() {
    let meshes = meshes();
    let clips = clips();
    let scene_irs = scene_irs();
    let cooked_scenes = cooked_scenes();
    let materials = materials();
    let skeletons = skeletons();
    let sounds = sounds();
    let imported_meshes = imported_meshes();
    for seed in &meshes {
        decode_cooked_mesh(seed).unwrap();
    }
    for seed in &clips {
        CompressedClip::decode(seed).unwrap();
    }
    for seed in &scene_irs {
        SceneIr::decode(seed).unwrap();
    }
    for seed in &cooked_scenes {
        CookedScene::decode(seed).unwrap();
    }
    for seed in &materials {
        decode_material(seed, &material_textures()).unwrap();
    }
    for seed in &skeletons {
        decode_skeleton(seed).unwrap();
    }
    for seed in &sounds {
        decode_audio(seed).unwrap();
    }
    for seed in &imported_meshes {
        ImportedMesh::from_bytes(seed).unwrap();
    }

    Fuzzer::new(Some(PROBE))
        .target(Target::new("pipeline_mesh_msh2", meshes, |bytes| {
            round_trip(
                bytes,
                decode_cooked_mesh_with_meshlets,
                |(mesh, meshlets)| encode_mesh(mesh, meshlets.as_ref()),
            );
            if let Ok(mesh) = decode_cooked_mesh(bytes) {
                mesh.bounds();
                mesh.triangle_count();
            }
        }))
        .target(Target::new("pipeline_anim_mani", clips, |bytes| {
            round_trip(bytes, CompressedClip::decode, CompressedClip::encode);
            // `to_ir` is not called: a clip of constant channels expands by design to up to
            // `MAX_CLIP_IR_VALUES` (256 MiB) from a few bytes, a bound `decode` enforces.
            if let Ok(clip) = CompressedClip::decode(bytes) {
                for track in 0..clip.tracks.len().min(4) {
                    clip.frame(track, 0);
                    clip.frame(track, u32::MAX);
                    clip.sample(track, 0.37);
                    clip.sample(track, f32::NAN);
                }
                clip.data_bytes();
            }
        }))
        .target(Target::new("pipeline_scene_ir", scene_irs, |bytes| {
            round_trip(bytes, SceneIr::decode, SceneIr::encode);
            if let Ok(scene) = SceneIr::decode(bytes) {
                for node in 0..scene.nodes.len().min(8) {
                    scene.world_matrix(node as u32);
                }
            }
        }))
        .target(Target::new("pipeline_scene_mscn", cooked_scenes, |bytes| {
            round_trip(bytes, CookedScene::decode, CookedScene::encode);
        }))
        .target(Target::new("pipeline_material_mmat", materials, |bytes| {
            let textures = material_textures();
            round_trip(
                bytes,
                |b| decode_material(b, &textures),
                |m| encode_material(m, &textures),
            );
        }))
        .target(Target::new("pipeline_skeleton_mskl", skeletons, |bytes| {
            round_trip(bytes, decode_skeleton, encode_skeleton);
            if let Ok(skin) = decode_skeleton(bytes) {
                skin.joint_of_node(2);
            }
        }))
        // Decode only: a `MAUD` record has no writer any more, and its f32 samples (NaN, past
        // full scale, three channels) are ones the cook refuses, so there is no encoder that
        // takes every decoded value back.
        .target(Target::new("pipeline_audio", sounds, |bytes| {
            let _ = decode_audio(bytes);
        }))
        .target(Target::new(
            "pipeline_mesh_msh1",
            imported_meshes,
            |bytes| {
                round_trip(bytes, ImportedMesh::from_bytes, ImportedMesh::to_bytes);
            },
        ))
        .target(physics_format::target())
        .run_or_panic();
}
