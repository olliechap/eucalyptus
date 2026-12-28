//! A lightmapped mesh source for tests that cook a world (LGT-66). `euc_world_render`'s streaming
//! test includes this file too.

use euc_lighting_bake::{generate_lightmap_uvs, LightmapMesh, UvSettings};

fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let word = (0..3).fold(0u32, |w, i| w << 8 | u32::from(*chunk.get(i).unwrap_or(&0)));
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                char::from(DIGITS[(word >> (18 - 6 * i) & 63) as usize])
            } else {
                '='
            });
        }
    }
    out
}

/// A 4 m slab with a second UV set, its buffer a data URI.
pub fn gltf() -> String {
    let floor = LightmapMesh::grid([4.0, 4.0], 2);
    let slab = generate_lightmap_uvs(&floor, &UvSettings::default())
        .unwrap()
        .apply(&floor);
    let n = slab.positions.len();
    let mut bytes = Vec::new();
    let mut put = |values: &mut dyn Iterator<Item = f32>| {
        values.for_each(|v| bytes.extend(v.to_le_bytes()));
    };
    put(&mut slab.positions.iter().flatten().copied());
    put(&mut (0..n).flat_map(|_| [0.0, 1.0, 0.0]));
    // Both sets: the importer wants a first before a second.
    for _ in 0..2 {
        put(&mut slab.uvs.as_ref().unwrap().iter().flatten().copied());
    }
    for index in &slab.indices {
        bytes.extend(index.to_le_bytes());
    }
    let (v3, v2, i) = (n * 12, n * 8, slab.indices.len());
    let starts = [0, v3, 2 * v3, 2 * v3 + v2, 2 * v3 + 2 * v2];
    let lengths = [v3, v3, v2, v2, i * 4];
    let views: Vec<String> = starts
        .iter()
        .zip(lengths)
        .map(|(at, len)| format!(r#"{{"buffer":0,"byteOffset":{at},"byteLength":{len}}}"#))
        .collect();
    format!(
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],
"nodes":[{{"mesh":0,"name":"slab"}}],
"meshes":[{{"name":"slab","primitives":[{{"attributes":{{"POSITION":0,"NORMAL":1,"TEXCOORD_0":2,"TEXCOORD_1":3}},"indices":4}}]}}],
"accessors":[
{{"bufferView":0,"componentType":5126,"count":{n},"type":"VEC3","min":[0,0,0],"max":[4,0,4]}},
{{"bufferView":1,"componentType":5126,"count":{n},"type":"VEC3"}},
{{"bufferView":2,"componentType":5126,"count":{n},"type":"VEC2"}},
{{"bufferView":3,"componentType":5126,"count":{n},"type":"VEC2"}},
{{"bufferView":4,"componentType":5125,"count":{i},"type":"SCALAR"}}],
"bufferViews":[{}],
"buffers":[{{"byteLength":{},"uri":"data:application/octet-stream;base64,{}"}}]}}"#,
        views.join(","),
        bytes.len(),
        base64(&bytes)
    )
}
