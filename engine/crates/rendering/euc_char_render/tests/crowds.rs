//! GPU tests of crowd bodies drawn from animation textures (CHAR-07) on whatever adapter is
//! present (lavapipe here). Each test returns early when there is no adapter. Generated data
//! only: bars, tubes and cubes, and atlases built from joint transforms.

use euc_char_render::{
    crowd_skin_wgsl, AnimTexture, CharacterDesc, CharacterError, CharacterFeature, Characters,
    CrowdClip, CrowdDesc, CrowdMeshId, CrowdStats, Crowds, SkinProfile,
};
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    DebugView, Mat4Ext, MaterialId, MeshData, Renderer, RendererDesc, View, ViewId,
};
use euc_rhi::Device;

const SIZE: u32 = 64;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn camera() -> View {
    View::perspective(ViewId(0), at(0.0, 1.0, 4.0), 1.0, SIZE, SIZE).looking_at(at(0.0, 1.0, 0.0))
}

struct Rig {
    r: Renderer,
    device: Device,
    characters: Characters,
    crowds: Crowds,
    material: MaterialId,
}

fn rig() -> Option<Rig> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let feature = CharacterFeature::new();
    let characters = feature.characters();
    let crowds = feature.crowds();
    r.add_feature(Box::new(feature)).expect("feature");
    let material = r
        .scene_mut()
        .add_material(SkinProfile::with_albedo([0.6, 0.5, 0.4]).standard_material());
    Some(Rig {
        r,
        device,
        characters,
        crowds,
        material,
    })
}

/// A bar 2 m tall: rings of four vertices; the lower rings follow joint 0, the middle ring is
/// shared, the upper rings follow joint 1, and one ring's weights do not sum to one.
fn bar() -> MeshData {
    let mut mesh = MeshData::default();
    let rings: [(f32, [u16; 4], [f32; 4]); 6] = [
        (0.0, [0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
        (0.5, [0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
        (1.0, [0, 1, 0, 0], [0.5, 0.5, 0.0, 0.0]),
        (1.25, [0, 1, 0, 0], [0.1, 0.3, 0.0, 0.0]),
        (1.5, [1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
        (2.0, [1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
    ];
    for (y, joints, weights) in rings {
        for (x, z) in [(-0.2, -0.2), (0.2, -0.2), (0.2, 0.2), (-0.2, 0.2)] {
            mesh.positions.push([x, y, z]);
            mesh.uvs.push([x + 0.5, y * 0.5]);
            mesh.joints.push(joints);
            mesh.weights.push(weights);
        }
    }
    for ring in 0..rings.len() as u32 - 1 {
        for side in 0..4 {
            let a = ring * 4 + side;
            let b = ring * 4 + (side + 1) % 4;
            mesh.indices.extend([a, a + 4, b, b, a + 4, b + 4]);
        }
    }
    mesh.normals = mesh.computed_normals();
    mesh.tangents = vec![[1.0, 0.0, 0.0, 1.0]; mesh.positions.len()];
    mesh
}

/// A cube of `half` skinned wholly to joint 0.
fn cube(half: f32) -> MeshData {
    let mut cube = MeshData::cube(half);
    cube.joints = vec![[0, 0, 0, 0]; cube.positions.len()];
    cube.weights = vec![[1.0, 0.0, 0.0, 0.0]; cube.positions.len()];
    cube
}

fn rows_of(t: &Transform) -> [f32; 12] {
    euc_renderer::math::instance_matrix(t, Vec3::ZERO).to_affine_rows()
}

/// The bar's two joints with the upper one bent by `angle` about Z at 1 m, and the whole lifted
/// by `lift`.
fn bend(angle: f32, lift: f32) -> [[f32; 12]; 2] {
    let pivot = Vec3::new(0.0, 1.0, 0.0);
    let rotation = Quat::from_axis_angle(Vec3::Z, angle);
    let up = Vec3::new(0.0, lift, 0.0);
    [
        rows_of(&Transform {
            translation: up,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        }),
        rows_of(&Transform {
            translation: pivot - rotation.rotate(pivot) + up,
            rotation,
            scale: Vec3::ONE,
        }),
    ]
}

/// Two clips for the bar's two joints: `swing` (key 11, 8 frames, the upper joint swinging) and
/// `lift` (key 22, 5 frames, the whole bar rising and falling).
fn atlas() -> AnimTexture {
    let mut atlas = AnimTexture::new(2, 30.0).unwrap();
    let swing: Vec<[f32; 12]> = (0..8)
        .flat_map(|f| bend(0.7 * (std::f32::consts::TAU * f as f32 / 8.0).sin(), 0.0))
        .collect();
    atlas.add_clip(11, 8.0 / 30.0, 8, &swing).unwrap();
    let lift: Vec<[f32; 12]> = (0..5)
        .flat_map(|f| bend(0.2, 0.3 * (std::f32::consts::TAU * f as f32 / 5.0).sin()))
        .collect();
    atlas.add_clip(22, 5.0 / 30.0, 5, &lift).unwrap();
    atlas
}

fn affine(m: &[f32; 12], p: Vec3) -> Vec3 {
    Vec3::new(
        m[0] * p.x + m[1] * p.y + m[2] * p.z + m[3],
        m[4] * p.x + m[5] * p.y + m[6] * p.z + m[7],
        m[8] * p.x + m[9] * p.y + m[10] * p.z + m[11],
    )
}

fn affine_vector(m: &[f32; 12], v: Vec3) -> Vec3 {
    Vec3::new(
        m[0] * v.x + m[1] * v.y + m[2] * v.z,
        m[4] * v.x + m[5] * v.y + m[6] * v.z,
        m[8] * v.x + m[9] * v.y + m[10] * v.z,
    )
}

/// The renderer's `affine_normal`: the cofactor of the 3x3 part times `n`.
fn affine_normal(m: &[f32; 12], n: Vec3) -> Vec3 {
    let c0 = Vec3::new(m[0], m[4], m[8]);
    let c1 = Vec3::new(m[1], m[5], m[9]);
    let c2 = Vec3::new(m[2], m[6], m[10]);
    let out = c1.cross(c2) * n.x + c2.cross(c0) * n.y + c0.cross(c1) * n.z;
    out * c0.dot(c1.cross(c2)).signum()
}

/// A vertex of `mesh` skinned by `rows` on the CPU: position, normal, tangent.
fn cpu_skin(rows: &[[f32; 12]], mesh: &MeshData, v: usize) -> (Vec3, Vec3, Vec3) {
    let p = Vec3::new(
        mesh.positions[v][0],
        mesh.positions[v][1],
        mesh.positions[v][2],
    );
    let n = Vec3::new(mesh.normals[v][0], mesh.normals[v][1], mesh.normals[v][2]);
    let t = Vec3::new(
        mesh.tangents[v][0],
        mesh.tangents[v][1],
        mesh.tangents[v][2],
    );
    let sum: f32 = mesh.weights[v].iter().sum();
    if sum <= f32::EPSILON {
        return (p, n, t);
    }
    let (mut op, mut on, mut ot) = (Vec3::ZERO, Vec3::ZERO, Vec3::ZERO);
    for i in 0..4 {
        let m = &rows[usize::from(mesh.joints[v][i])];
        let w = mesh.weights[v][i] / sum;
        op += affine(m, p) * w;
        on += affine_normal(m, n) * w;
        ot += affine_vector(m, t) * w;
    }
    (op, on, ot)
}

/// Runs `CROWD_SKIN_WGSL` in a compute pass over the bar's vertices at `clip` and `phase`, with
/// last frame at `prev_phase`: four vec4s a vertex (position, normal, tangent, previous
/// position).
fn gpu_skin(
    device: &Device,
    atlas: &AnimTexture,
    mesh: &MeshData,
    clip: CrowdClip,
    phase: f32,
    prev_phase: f32,
) -> Vec<[f32; 16]> {
    use euc_rhi::{
        BindGroupDesc, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource, BindingType,
        BufferDesc, BufferUsage, ComputePassDesc, ComputePipelineDesc, Format, PipelineDesc,
        ShaderLibrary, ShaderStages, TextureDesc, TextureUsage,
    };
    // The renderer's affine helpers, as `SCENE_WGSL` has them, and the crowd functions moved to
    // group 0.
    let source = format!(
        "{}
fn affine_point(r0: vec4<f32>, r1: vec4<f32>, r2: vec4<f32>, p: vec3<f32>) -> vec3<f32> {{
    let h = vec4<f32>(p, 1.0);
    return vec3<f32>(dot(r0, h), dot(r1, h), dot(r2, h));
}}
fn affine_vector(r0: vec4<f32>, r1: vec4<f32>, r2: vec4<f32>, v: vec3<f32>) -> vec3<f32> {{
    return vec3<f32>(dot(r0.xyz, v), dot(r1.xyz, v), dot(r2.xyz, v));
}}
fn affine_normal(r0: vec4<f32>, r1: vec4<f32>, r2: vec4<f32>, n: vec3<f32>) -> vec3<f32> {{
    let c0 = vec3<f32>(r0.x, r1.x, r2.x);
    let c1 = vec3<f32>(r0.y, r1.y, r2.y);
    let c2 = vec3<f32>(r0.z, r1.z, r2.z);
    let m = n.x * cross(c1, c2) + n.y * cross(c2, c0) + n.z * cross(c0, c1);
    return m * sign(dot(c0, cross(c1, c2)));
}}
@group(0) @binding(0) var<storage, read> vin: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read_write> vout: array<vec4<f32>>;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {{
    let i = id.x;
    let p = vin[6u * i].xyz;
    let n = vin[6u * i + 1u].xyz;
    let t = vin[6u * i + 2u];
    let w = vin[6u * i + 3u];
    let j = vec4<u32>(vin[6u * i + 4u]);
    let c = bitcast<vec4<u32>>(vin[6u * i + 5u]);
    let cur = crowd_pick(c.x, c.y, bitcast<f32>(c.z));
    let prev = crowd_pick(c.x, c.y, bitcast<f32>(c.w));
    vout[4u * i] = vec4<f32>(crowd_skin_point(cur, j, w, p), 0.0);
    vout[4u * i + 1u] = vec4<f32>(crowd_skin_normal(cur, j, w, n), 0.0);
    vout[4u * i + 2u] = crowd_skin_tangent(cur, j, w, t);
    vout[4u * i + 3u] = vec4<f32>(crowd_skin_point(prev, j, w, p), 0.0);
}}
",
        crowd_skin_wgsl().replace("@group(2)", "@group(0)")
    );
    let layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc::new(
            "crowd twin",
            vec![
                BindGroupLayoutEntry::new(0, ShaderStages::COMPUTE, BindingType::STORAGE_READ),
                BindGroupLayoutEntry::new(1, ShaderStages::COMPUTE, BindingType::STORAGE_RW),
                BindGroupLayoutEntry::new(
                    2,
                    ShaderStages::COMPUTE,
                    BindingType::TEXTURE_2D_UNFILTERED,
                ),
            ],
        ))
        .unwrap();
    let library = ShaderLibrary::new();
    let pipeline = device.pipeline_cache().get_or_create_blocking(
        &PipelineDesc::Compute(ComputePipelineDesc {
            label: "crowd twin".into(),
            shader: library.stage(&source, "main"),
            layouts: vec![layout],
            push_constant_bytes: 0,
        }),
        &library,
    );
    let (first, frames) = atlas.clip_rows(Some(clip));
    let mut input: Vec<u8> = Vec::new();
    for v in 0..mesh.positions.len() {
        let [x, y, z] = mesh.positions[v];
        let [nx, ny, nz] = mesh.normals[v];
        let floats = [
            [x, y, z, 1.0],
            [nx, ny, nz, 0.0],
            mesh.tangents[v],
            mesh.weights[v],
            mesh.joints[v].map(f32::from),
            [
                f32::from_bits(first),
                f32::from_bits(frames),
                phase,
                prev_phase,
            ],
        ];
        for f in floats.iter().flatten() {
            input.extend(f.to_le_bytes());
        }
    }
    let count = mesh.positions.len();
    let usage = BufferUsage::STORAGE | BufferUsage::COPY_SRC | BufferUsage::COPY_DST;
    let vin = device
        .create_buffer_init(
            &BufferDesc::new("crowd twin in", input.len() as u64, usage),
            &input,
        )
        .unwrap();
    let out_size = (count * 64) as u64;
    let vout = device
        .create_buffer_init(
            &BufferDesc::new("crowd twin out", out_size, usage),
            &vec![0u8; out_size as usize],
        )
        .unwrap();
    let (w, h) = atlas.extent();
    let texels: Vec<u8> = atlas
        .texels()
        .iter()
        .flat_map(|f| f.to_le_bytes())
        .collect();
    let texture = device
        .create_texture_with_levels(
            &TextureDesc::d2(
                "crowd twin atlas",
                w,
                h,
                Format::Rgba32Float,
                TextureUsage::SAMPLED,
            ),
            &[&texels],
        )
        .unwrap();
    let group = device
        .create_bind_group(&BindGroupDesc::sequential(
            "crowd twin",
            layout,
            vec![
                BindingResource::buffer(vin),
                BindingResource::buffer(vout),
                BindingResource::Texture(texture),
            ],
        ))
        .unwrap();
    device.submit_with("crowd twin", |encoder| {
        encoder.begin_compute_pass(&ComputePassDesc::new("crowd twin"));
        encoder.set_pipeline(pipeline);
        encoder.set_bind_group(0, group);
        encoder.dispatch(count as u32, 1, 1);
        encoder.end_compute_pass();
    });
    let floats: Vec<f32> = device
        .read_buffer(vout, 0, out_size)
        .unwrap()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    floats.as_chunks::<16>().0.to_vec()
}

#[test]
fn crowd_skinning_matches_the_cpu_twin() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let atlas = atlas();
    let mesh = bar();
    let mut rows = Vec::new();
    let mut prev_rows = Vec::new();
    let mut worst = 0.0f32;
    for clip in [CrowdClip(0), CrowdClip(1)] {
        let frames = f32::from(atlas.clips()[usize::from(clip.0)].frames);
        // On frames, between frames, and across the wrap.
        let phases = [
            0.0,
            1.0 / frames,
            3.0 / frames,
            0.5 / frames,
            2.37 / frames,
            0.5,
            0.97,
            0.999,
            1.0 - 0.25 / frames,
        ];
        for (k, &phase) in phases.iter().enumerate() {
            let prev_phase = phases[(k + 4) % phases.len()];
            let got = gpu_skin(&device, &atlas, &mesh, clip, phase, prev_phase);
            atlas.sample_rows(Some(clip), phase, &mut rows);
            atlas.sample_rows(Some(clip), prev_phase, &mut prev_rows);
            for (v, out) in got.iter().enumerate() {
                let (p, n, t) = cpu_skin(&rows, &mesh, v);
                let (pp, _, _) = cpu_skin(&prev_rows, &mesh, v);
                let pairs = [
                    (p, Vec3::new(out[0], out[1], out[2])),
                    (n, Vec3::new(out[4], out[5], out[6])),
                    (t, Vec3::new(out[8], out[9], out[10])),
                    (pp, Vec3::new(out[12], out[13], out[14])),
                ];
                for (k, (want, got)) in pairs.iter().enumerate() {
                    let d = (*want - *got).length();
                    worst = worst.max(d);
                    assert!(
                        d <= 1e-4,
                        "clip {clip:?} phase {phase} vertex {v} value {k}: {got:?} != {want:?}"
                    );
                }
                assert_eq!(out[11], mesh.tangents[v][3], "the tangent's sign stays");
            }
        }
    }
    println!("worst crowd twin difference: {worst}");
}

/// The bar as a crowd mesh on the atlas, and as a character mesh.
struct Bar {
    crowd: CrowdMeshId,
    character: euc_char_render::CharacterMeshId,
    atlas: std::sync::Arc<AnimTexture>,
}

fn add_bar(rig: &mut Rig) -> Bar {
    let mesh = bar();
    let atlas_id = rig.crowds.add_atlas(&rig.device, atlas()).unwrap();
    let crowd = rig
        .crowds
        .add_mesh(&rig.device, rig.r.scene_mut(), &mesh, atlas_id)
        .unwrap();
    let character = rig
        .characters
        .add_mesh(&rig.device, rig.r.scene_mut(), &mesh)
        .unwrap();
    Bar {
        crowd,
        character,
        atlas: rig.crowds.atlas(atlas_id).unwrap(),
    }
}

fn capture(rig: &mut Rig, view: DebugView) -> Vec<u8> {
    rig.r.set_debug_view(view);
    rig.r
        .render_and_capture(&[camera()], ViewId(0))
        .unwrap()
        .to_rgba8()
        .unwrap()
}

/// Pixels covered in a `Depth` capture (the background is black).
fn covered(depth: &[u8]) -> Vec<bool> {
    depth.chunks(4).map(|p| p[..3] != [0, 0, 0]).collect()
}

/// Compares two captures: the share of covered pixels whose coverage differs, and the largest
/// channel difference where both cover.
fn compare(a: &[u8], a_cover: &[bool], b: &[u8], b_cover: &[bool]) -> (f32, u8) {
    let any = a_cover
        .iter()
        .zip(b_cover)
        .filter(|(x, y)| **x || **y)
        .count();
    let differ = a_cover.iter().zip(b_cover).filter(|(x, y)| x != y).count();
    let mut worst = 0u8;
    for (i, (x, y)) in a_cover.iter().zip(b_cover).enumerate() {
        if *x && *y {
            for c in 0..3 {
                worst = worst.max(a[i * 4 + c].abs_diff(b[i * 4 + c]));
            }
        }
    }
    (differ as f32 / any.max(1) as f32, worst)
}

/// Captures `Normals` then `Depth` of the crowd rig and the character rig in step, so both
/// draw the same frame numbers (the view's jitter follows the frame).
fn twin_captures(crowd: &mut Rig, character: &mut Rig) -> [Vec<u8>; 4] {
    let crowd_normals = capture(crowd, DebugView::Normals);
    let char_normals = capture(character, DebugView::Normals);
    let crowd_depth = capture(crowd, DebugView::Depth);
    let char_depth = capture(character, DebugView::Depth);
    [crowd_normals, crowd_depth, char_normals, char_depth]
}

/// Asserts the crowd rig's captures match the character rig's; returns the share of covered
/// pixels whose coverage differs and the largest channel difference.
fn assert_twins(captures: &[Vec<u8>; 4], what: &str) -> (f32, u8) {
    let [crowd_normals, crowd_depth, char_normals, char_depth] = captures;
    let (a, b) = (covered(crowd_depth), covered(char_depth));
    assert!(
        a.iter().filter(|c| **c).count() > 40,
        "{what}: the bar is drawn"
    );
    let mut worst = (0.0f32, 0u8);
    for (x, y) in [(crowd_normals, char_normals), (crowd_depth, char_depth)] {
        let (share, channel) = compare(x, &a, y, &b);
        worst = (worst.0.max(share), worst.1.max(channel));
        assert!(share <= 0.01, "{what}: {share} of pixels differ");
        assert!(channel <= 2, "{what}: channels differ by {channel}");
    }
    worst
}

#[test]
fn a_crowd_member_draws_like_its_character_twin() {
    let (Some(mut crowd_rig), Some(mut char_rig)) = (rig(), rig()) else {
        return;
    };
    let bar = add_bar(&mut crowd_rig);
    let twin_bar = add_bar(&mut char_rig);
    let clip = bar.atlas.clip(11);
    let mut rows = Vec::new();
    let mut worst = (0.0f32, 0u8);
    for (phase, facing) in [(0.3, 0.0), (0.71, 0.0), (0.3, 2.2), (0.55, -0.8)] {
        let rotation = Quat::from_axis_angle(Vec3::Y, facing);
        let id = crowd_rig
            .crowds
            .spawn(
                crowd_rig.r.scene_mut(),
                CrowdDesc {
                    rotation,
                    ..CrowdDesc::new(bar.crowd, crowd_rig.material, WorldPos::ORIGIN)
                },
            )
            .unwrap();
        crowd_rig.crowds.set_frame(id, clip, phase).unwrap();
        let character = char_rig
            .characters
            .spawn(
                char_rig.r.scene_mut(),
                CharacterDesc {
                    rotation,
                    cast_shadow: false,
                    ..CharacterDesc::new(twin_bar.character, char_rig.material, WorldPos::ORIGIN)
                },
            )
            .unwrap();
        bar.atlas.sample_rows(clip, phase, &mut rows);
        char_rig
            .characters
            .set_pose_rows(char_rig.r.scene_mut(), character, &rows)
            .unwrap();
        let captures = twin_captures(&mut crowd_rig, &mut char_rig);
        let (share, channel) = assert_twins(&captures, &format!("phase {phase} facing {facing}"));
        worst = (worst.0.max(share), worst.1.max(channel));
        crowd_rig.crowds.despawn(crowd_rig.r.scene_mut(), id);
        char_rig
            .characters
            .despawn(char_rig.r.scene_mut(), character);
    }
    println!(
        "crowd against character: {:.4} of covered pixels differ, channels by {}",
        worst.0, worst.1
    );
}

/// The capture's pixels where `cover` is set.
fn pixels_where(image: &[u8], cover: &[bool]) -> Vec<[u8; 3]> {
    cover
        .iter()
        .enumerate()
        .filter(|(_, c)| **c)
        .map(|(i, _)| [image[i * 4], image[i * 4 + 1], image[i * 4 + 2]])
        .collect()
}

#[test]
fn motion_vectors_follow_the_phase_and_snaps_have_none() {
    let Some(mut rig) = rig() else {
        return;
    };
    let bar = add_bar(&mut rig);
    let swing = bar.atlas.clip(11);
    let lift = bar.atlas.clip(22);
    let id = rig
        .crowds
        .spawn(
            rig.r.scene_mut(),
            CrowdDesc::new(bar.crowd, rig.material, WorldPos::ORIGIN),
        )
        .unwrap();
    rig.crowds.set_frame(id, swing, 0.0).unwrap();
    let still = |image: &[u8], cover: &[bool]| {
        let zero = [image[0], image[1], image[2]];
        pixels_where(image, cover)
            .iter()
            .all(|p| p[0].abs_diff(zero[0]) <= 1 && p[1].abs_diff(zero[1]) <= 1)
    };
    let moving = |image: &[u8], cover: &[bool]| {
        let zero = [image[0], image[1], image[2]];
        pixels_where(image, cover)
            .iter()
            .filter(|p| p[0].abs_diff(zero[0]) > 3 || p[1].abs_diff(zero[1]) > 3)
            .count()
    };
    let cover = covered(&capture(&mut rig, DebugView::Depth));
    // The phase advances: the swinging limb moves.
    rig.crowds.set_frame(id, swing, 0.2).unwrap();
    let motion = capture(&mut rig, DebugView::MotionVectors);
    assert!(moving(&motion, &cover) > 5, "the limb moves with the phase");
    // A clip change draws with no motion.
    rig.crowds.set_frame(id, lift, 0.6).unwrap();
    let motion = capture(&mut rig, DebugView::MotionVectors);
    let cover = covered(&capture(&mut rig, DebugView::Depth));
    assert!(still(&motion, &cover), "a clip change has no motion");
    // Only translating: the instance's motion.
    rig.crowds
        .set_transform(
            rig.r.scene_mut(),
            id,
            at(0.3, 0.0, 0.0),
            Quat::IDENTITY,
            Vec3::ONE,
        )
        .unwrap();
    let motion = capture(&mut rig, DebugView::MotionVectors);
    assert!(moving(&motion, &covered(&capture(&mut rig, DebugView::Depth))) > 5);
    // A teleport (with a new phase too) has none.
    rig.crowds.set_frame(id, lift, 0.9).unwrap();
    rig.crowds
        .teleport(
            rig.r.scene_mut(),
            id,
            at(-0.3, 0.0, 0.0),
            Quat::IDENTITY,
            Vec3::ONE,
        )
        .unwrap();
    let motion = capture(&mut rig, DebugView::MotionVectors);
    let cover = covered(&capture(&mut rig, DebugView::Depth));
    assert!(still(&motion, &cover), "a teleport has no motion");
    // A new member's first draw has none, though its phase is far from 0.
    rig.crowds.despawn(rig.r.scene_mut(), id);
    let id = rig
        .crowds
        .spawn(
            rig.r.scene_mut(),
            CrowdDesc::new(bar.crowd, rig.material, WorldPos::ORIGIN),
        )
        .unwrap();
    rig.crowds.set_frame(id, swing, 0.4).unwrap();
    let motion = capture(&mut rig, DebugView::MotionVectors);
    let cover = covered(&capture(&mut rig, DebugView::Depth));
    assert!(still(&motion, &cover), "a first draw has no motion");
}

#[test]
fn members_batch_by_mesh_and_culled_ones_are_not_drawn() {
    let Some(mut rig) = rig() else {
        return;
    };
    let first = rig.crowds.add_atlas(&rig.device, atlas()).unwrap();
    let second = rig.crowds.add_atlas(&rig.device, atlas()).unwrap();
    let meshes = [
        rig.crowds
            .add_mesh(&rig.device, rig.r.scene_mut(), &bar(), first)
            .unwrap(),
        rig.crowds
            .add_mesh(&rig.device, rig.r.scene_mut(), &cube(0.2), second)
            .unwrap(),
        rig.crowds
            .add_mesh(&rig.device, rig.r.scene_mut(), &cube(0.1), first)
            .unwrap(),
    ];
    // In view: 3, 2 and 4 members; behind the camera: one of each.
    let mut members = Vec::new();
    for (m, count) in [(2usize, 4), (0, 3), (1, 2)] {
        for k in 0..count {
            let x = -1.0 + 0.5 * k as f64;
            for (z, behind) in [(0.0, false), (9.0, true)] {
                if behind && k > 0 {
                    continue;
                }
                let id = rig
                    .crowds
                    .spawn(
                        rig.r.scene_mut(),
                        CrowdDesc::new(meshes[m], rig.material, at(x, 0.5 * m as f64, z)),
                    )
                    .unwrap();
                rig.crowds.set_frame(id, Some(CrowdClip(0)), 0.1).unwrap();
                members.push(id);
            }
        }
    }
    let _ = capture(&mut rig, DebugView::None);
    let batches = rig.crowds.batches();
    assert_eq!(
        batches
            .iter()
            .map(|b| (b.mesh, b.instances))
            .collect::<Vec<_>>(),
        vec![(meshes[0], 3), (meshes[1], 2), (meshes[2], 4)]
    );
    assert_eq!(
        batches.iter().map(|b| b.first_instance).collect::<Vec<_>>(),
        vec![0, 3, 5]
    );
    assert_eq!(batches[1].atlas, second);
    let atlas_bytes = 2 * atlas().resident_bytes();
    assert_eq!(
        rig.crowds.stats(),
        CrowdStats {
            members: 12,
            drawn: 9,
            culled: 3,
            batches: 3,
            unbaked: 0,
            atlas_bytes,
        }
    );
    let counters = rig.r.feature_counters(CharacterFeature::NAME);
    for (name, want) in [
        ("crowd_members", 12),
        ("crowd_drawn", 9),
        ("crowd_batches", 3),
        ("crowd_unbaked", 0),
        ("characters", 0),
    ] {
        assert!(counters.contains(&(name, want)), "{name}: {counters:?}");
    }
    // No member is a skinned mesh of geometry's pass, and characters' counters are untouched.
    let skinning = rig.characters.skinning();
    for id in &members {
        assert!(!skinning.contains(rig.crowds.instance(*id).unwrap()));
    }
    assert_eq!(rig.characters.stats(), Default::default());
    assert!(rig
        .r
        .last_report()
        .passes
        .iter()
        .any(|p| p == "view0/char.crowd"));
}

#[test]
fn clip_spheres_hold_every_frame() {
    let Some(mut rig) = rig() else {
        return;
    };
    let atlas_id = rig.crowds.add_atlas(&rig.device, atlas()).unwrap();
    let mesh = bar();
    let crowd = rig
        .crowds
        .add_mesh(&rig.device, rig.r.scene_mut(), &mesh, atlas_id)
        .unwrap();
    let atlas = rig.crowds.atlas(atlas_id).unwrap();
    let mut rows = Vec::new();
    let transforms = [
        (at(0.0, 0.0, 0.0), Quat::IDENTITY, Vec3::ONE),
        (
            at(3.0, -1.0, 2.0),
            Quat::from_axis_angle(Vec3::Y, 1.1),
            Vec3::new(2.0, 0.5, 1.0),
        ),
        (
            at(-5.0, 2.0, -1.0),
            Quat::from_axis_angle(Vec3::new(0.70710677, 0.70710677, 0.0), 0.7),
            Vec3::new(0.7, 1.6, 1.2),
        ),
    ];
    for (position, rotation, scale) in transforms {
        let id = rig
            .crowds
            .spawn(
                rig.r.scene_mut(),
                CrowdDesc {
                    rotation,
                    scale,
                    ..CrowdDesc::new(crowd, rig.material, position)
                },
            )
            .unwrap();
        let instance = rig.crowds.instance(id).unwrap();
        let placed = rig.r.scene().transform(instance).unwrap().to_affine_rows();
        for clip in [None, Some(CrowdClip(0)), Some(CrowdClip(1))] {
            rig.crowds.set_frame(id, clip, 0.0).unwrap();
            let (center, radius) = rig.crowds.bounds(rig.r.scene(), id).unwrap();
            for k in 0..64 {
                let phase = k as f32 / 64.0;
                atlas.sample_rows(clip, phase, &mut rows);
                for v in 0..mesh.positions.len() {
                    let (p, _, _) = cpu_skin(&rows, &mesh, v);
                    let world = affine(&placed, p);
                    assert!(
                        (world - center).length() <= radius * (1.0 + 1e-4) + 1e-4,
                        "{clip:?} phase {phase} vertex {v} outside"
                    );
                }
            }
        }
        rig.crowds.despawn(rig.r.scene_mut(), id);
    }
}

#[test]
fn unbaked_clips_draw_the_bind_pose_and_are_counted() {
    let (Some(mut rig), Some(mut char_rig)) = (rig(), rig()) else {
        return;
    };
    let bar = add_bar(&mut rig);
    let twin_bar = add_bar(&mut char_rig);
    // A character in its bind pose.
    char_rig
        .characters
        .spawn(
            char_rig.r.scene_mut(),
            CharacterDesc {
                cast_shadow: false,
                ..CharacterDesc::new(twin_bar.character, char_rig.material, WorldPos::ORIGIN)
            },
        )
        .unwrap();
    // No clip, then a clip past the atlas: both draw the bind pose.
    for clip in [None, Some(CrowdClip(9))] {
        let id = rig
            .crowds
            .spawn(
                rig.r.scene_mut(),
                CrowdDesc::new(bar.crowd, rig.material, WorldPos::ORIGIN),
            )
            .unwrap();
        rig.crowds.set_frame(id, clip, 0.4).unwrap();
        let captures = twin_captures(&mut rig, &mut char_rig);
        assert_twins(&captures, &format!("{clip:?}"));
        assert_eq!(rig.crowds.stats().unbaked, 1, "{clip:?}");
        assert!(rig
            .r
            .feature_counters(CharacterFeature::NAME)
            .contains(&("crowd_unbaked", 1)));
        rig.crowds.set_frame(id, Some(CrowdClip(0)), 0.4).unwrap();
        let _ = capture(&mut rig, DebugView::None);
        let _ = capture(&mut char_rig, DebugView::None);
        assert_eq!(rig.crowds.stats().unbaked, 0);
        rig.crowds.despawn(rig.r.scene_mut(), id);
    }
}

#[test]
fn bad_crowd_meshes_and_ids_are_refused() {
    let Some(mut rig) = rig() else {
        return;
    };
    let atlas_id = rig.crowds.add_atlas(&rig.device, atlas()).unwrap();
    let unskinned = MeshData::cube(0.5);
    assert!(matches!(
        rig.crowds
            .add_mesh(&rig.device, rig.r.scene_mut(), &unskinned, atlas_id),
        Err(CharacterError::NotSkinned)
    ));
    let mut past = cube(0.5);
    past.joints[3] = [0, 2, 0, 0];
    assert!(matches!(
        rig.crowds
            .add_mesh(&rig.device, rig.r.scene_mut(), &past, atlas_id),
        Err(CharacterError::CrowdJoints { mesh: 2, atlas: 2 })
    ));
    let unknown = euc_char_render::CrowdAtlasId(7);
    assert!(matches!(
        rig.crowds
            .add_mesh(&rig.device, rig.r.scene_mut(), &cube(0.5), unknown),
        Err(CharacterError::UnknownAtlas(_))
    ));
    assert!(matches!(
        rig.crowds.spawn(
            rig.r.scene_mut(),
            CrowdDesc::new(CrowdMeshId(3), rig.material, WorldPos::ORIGIN)
        ),
        Err(CharacterError::UnknownCrowdMesh(_))
    ));
    let stale = euc_char_render::CrowdId(40);
    assert!(matches!(
        rig.crowds.set_frame(stale, None, 0.0),
        Err(CharacterError::UnknownCrowd(_))
    ));
    assert!(matches!(
        rig.crowds.teleport(
            rig.r.scene_mut(),
            stale,
            WorldPos::ORIGIN,
            Quat::IDENTITY,
            Vec3::ONE
        ),
        Err(CharacterError::UnknownCrowd(_))
    ));
    assert!(rig.crowds.bounds(rig.r.scene(), stale).is_none());
    // An atlas past the limits cannot be made, so it never reaches `add_atlas`.
    let mut big = AnimTexture::new(2, 30.0).unwrap();
    let rows = vec![[0.0f32; 12]; 2 * 8192];
    assert!(matches!(
        big.add_clip(1, 1.0, 8192, &rows),
        Err(euc_char_render::AnimTextureError::TooLarge(_))
    ));
    assert!(AnimTexture::new(2731, 30.0).is_err());
    // A NaN phase draws frame 0 and never panics.
    let mesh = rig
        .crowds
        .add_mesh(&rig.device, rig.r.scene_mut(), &cube(0.5), atlas_id)
        .unwrap();
    let id = rig
        .crowds
        .spawn(
            rig.r.scene_mut(),
            CrowdDesc::new(mesh, rig.material, WorldPos::ORIGIN),
        )
        .unwrap();
    rig.crowds
        .set_frame(id, Some(CrowdClip(0)), f32::NAN)
        .unwrap();
    let _ = capture(&mut rig, DebugView::None);
    assert_eq!(rig.crowds.stats().drawn, 1);
}

#[test]
fn debug_views_tint_crowd_members() {
    let Some(mut rig) = rig() else {
        return;
    };
    let atlas_id = rig.crowds.add_atlas(&rig.device, atlas()).unwrap();
    let a = rig
        .crowds
        .add_mesh(&rig.device, rig.r.scene_mut(), &cube(0.3), atlas_id)
        .unwrap();
    let b = rig
        .crowds
        .add_mesh(&rig.device, rig.r.scene_mut(), &cube(0.3), atlas_id)
        .unwrap();
    let left = rig
        .crowds
        .spawn(
            rig.r.scene_mut(),
            CrowdDesc::new(a, rig.material, at(-1.0, 1.0, 0.0)),
        )
        .unwrap();
    let right = rig
        .crowds
        .spawn(
            rig.r.scene_mut(),
            CrowdDesc::new(b, rig.material, at(1.0, 1.0, 0.0)),
        )
        .unwrap();
    let mut character_mesh = cube(0.3);
    character_mesh.joints = vec![[0, 0, 0, 0]; character_mesh.positions.len()];
    let cm = rig
        .characters
        .add_mesh(&rig.device, rig.r.scene_mut(), &character_mesh)
        .unwrap();
    let character = rig
        .characters
        .spawn(
            rig.r.scene_mut(),
            CharacterDesc::new(cm, rig.material, at(0.0, 2.0, 0.0)),
        )
        .unwrap();
    let set = |r: &mut Renderer, value: &str| {
        let value = value.to_string();
        r.apply_settings(&|key| match key {
            "r.char.debug_view" => Some(SettingValue::Text(value.clone())),
            _ => None,
        });
    };
    let tint = |rig: &Rig, instance| rig.r.scene().overrides(instance).unwrap().tint;
    let own = tint(&rig, rig.crowds.instance(left).unwrap());
    let _ = capture(&mut rig, DebugView::None);
    set(&mut rig.r, "batch");
    // Two frames: the first finds the batches, the second tints by them.
    let _ = capture(&mut rig, DebugView::None);
    let _ = capture(&mut rig, DebugView::None);
    let (l, r) = (
        tint(&rig, rig.crowds.instance(left).unwrap()),
        tint(&rig, rig.crowds.instance(right).unwrap()),
    );
    let palette = euc_char_render::PROFILE_PALETTE;
    assert_eq!(l, [palette[0][0], palette[0][1], palette[0][2], 1.0]);
    assert_eq!(r, [palette[1][0], palette[1][1], palette[1][2], 1.0]);
    assert_eq!(
        tint(&rig, rig.characters.instance(character).unwrap()),
        [0.5, 0.5, 0.5, 1.0]
    );
    set(&mut rig.r, "lod");
    let _ = capture(&mut rig, DebugView::None);
    assert_eq!(
        tint(&rig, rig.crowds.instance(left).unwrap()),
        [1.0, 0.5, 0.1, 1.0]
    );
    set(&mut rig.r, "off");
    let _ = capture(&mut rig, DebugView::None);
    assert_eq!(tint(&rig, rig.crowds.instance(left).unwrap()), own);
    assert_eq!(tint(&rig, rig.crowds.instance(right).unwrap()), own);
    assert_eq!(tint(&rig, rig.characters.instance(character).unwrap()), own);
}

#[test]
fn a_crowd_member_fades_by_the_view_only_with_its_flags() {
    use euc_renderer::{ViewFade, FLAG_HIDDEN, FLAG_MOVES, FLAG_NEAR_FADE, FLAG_SIGHT_FADE};
    let Some(mut rig) = rig() else {
        return;
    };
    let bar = add_bar(&mut rig);
    let desc = CrowdDesc::new(bar.crowd, rig.material, at(0.0, 0.0, 0.0));
    let id = rig.crowds.spawn(rig.r.scene_mut(), desc).unwrap();
    let instance = rig.crowds.instance(id).unwrap();
    rig.r.set_debug_view(DebugView::Albedo);
    let drawn = |rig: &mut Rig, fade: ViewFade| {
        let image = rig
            .r
            .render_and_capture(&[camera().with_fade(fade)], ViewId(0))
            .unwrap()
            .to_rgba8()
            .unwrap();
        image.chunks(4).filter(|p| p[0] > 0).count()
    };
    let gone = ViewFade::near(8.0, 9.0);
    let solid = drawn(&mut rig, ViewFade::default());
    assert!(solid > 100, "{solid} pixels");
    assert_eq!(drawn(&mut rig, gone), solid, "no flag, no fade");
    // Only the fades are set: the member stays hidden from the scene's own passes.
    rig.crowds
        .set_fade_flags(rig.r.scene_mut(), id, FLAG_NEAR_FADE | 1 << 20)
        .unwrap();
    let flags = |rig: &Rig| rig.r.scene().flags(instance).unwrap();
    assert_eq!(flags(&rig), FLAG_HIDDEN | FLAG_MOVES | FLAG_NEAR_FADE);
    // Its front face is 3.8 m away: half way through this ramp, then past its end.
    let half = drawn(&mut rig, ViewFade::near(2.8, 4.8));
    let share = half as f32 / solid as f32;
    assert!((0.35..0.65).contains(&share), "{half} of {solid} pixels");
    assert_eq!(drawn(&mut rig, gone), 0);
    rig.crowds
        .set_fade_flags(rig.r.scene_mut(), id, FLAG_SIGHT_FADE)
        .unwrap();
    assert_eq!(flags(&rig), FLAG_HIDDEN | FLAG_MOVES | FLAG_SIGHT_FADE);
    assert_eq!(drawn(&mut rig, gone), solid);
    rig.crowds.despawn(rig.r.scene_mut(), id);
    assert!(matches!(
        rig.crowds.set_fade_flags(rig.r.scene_mut(), id, 0),
        Err(CharacterError::UnknownCrowd(_))
    ));
    assert_eq!(rig.device.take_validation_errors(), Vec::new());
}

/// A game that knows its crowd's bounds gives them: every clip then has that sphere, and one
/// that holds nothing is refused.
#[test]
fn a_crowd_mesh_can_bring_its_own_bounds() {
    let Some(mut rig) = rig() else {
        return;
    };
    let atlas_id = rig.crowds.add_atlas(&rig.device, atlas()).unwrap();
    let mut add = |bounds| {
        let scene = rig.r.scene_mut();
        rig.crowds
            .add_mesh_with_bounds(&rig.device, scene, &bar(), atlas_id, bounds)
    };
    for bad in [
        (Vec3::ZERO, 0.0),
        (Vec3::ZERO, f32::NAN),
        (Vec3::new(f32::INFINITY, 0.0, 0.0), 1.0),
    ] {
        assert!(add(Some(bad)).is_err(), "{bad:?}");
    }
    let crowd = add(Some((Vec3::new(0.0, 1.0, 0.0), 2.5))).unwrap();
    let desc = CrowdDesc::new(crowd, rig.material, at(0.0, 0.0, 0.0));
    let id = rig.crowds.spawn(rig.r.scene_mut(), desc).unwrap();
    for clip in [None, Some(CrowdClip(0)), Some(CrowdClip(1))] {
        rig.crowds.set_frame(id, clip, 0.0).unwrap();
        let (center, radius) = rig.crowds.bounds(rig.r.scene(), id).unwrap();
        assert!((center - Vec3::new(0.0, 1.0, 0.0)).length() < 1e-5);
        assert!((radius - 2.5).abs() < 1e-5, "{clip:?}: {radius}");
    }
}
