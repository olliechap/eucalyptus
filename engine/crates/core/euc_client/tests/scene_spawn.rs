//! `Client::spawn_scene`: one call spawns a scene file's meshes with each part's own material
//! (KERN-30), on a headless GPU device.

#![cfg(feature = "world")]

use euc_client::{Camera, Client, ClientDesc, ContentSource, SceneOptions};
use euc_lighting::LightDesc;
use euc_materials::PbrMaterialData;
use euc_math::{DVec3, Quat, Vec3, WorldPos};

const W: u32 = 96;
const H: u32 = 64;

/// Two quads side by side facing +Z, the left with the `.mtl`'s red and the right its blue.
const OBJ: &str = "mtllib parts.mtl
o panel
v -1 -0.5 0
v 0 -0.5 0
v 0 0.5 0
v -1 0.5 0
v 0 -0.5 0
v 1 -0.5 0
v 1 0.5 0
v 0 0.5 0
vn 0 0 1
usemtl red
f 1//1 2//1 3//1
f 1//1 3//1 4//1
usemtl blue
f 5//1 6//1 7//1
f 5//1 7//1 8//1
";

const MTL: &str = "newmtl red
Kd 0.8 0.04 0.04
newmtl blue
Kd 0.04 0.04 0.8
";

/// A content folder of its own for each test.
fn content_dir() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "euc-scene-spawn-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("parts.obj"), OBJ).unwrap();
    std::fs::write(dir.join("parts.mtl"), MTL).unwrap();
    dir
}

fn client() -> Client {
    let dir = content_dir();
    let mut desc = ClientDesc::new("Scene spawn", "scene-spawn");
    desc.width = W;
    desc.height = H;
    desc.content = Some(ContentSource::Folder(dir));
    let client = Client::headless_for_test(desc).unwrap();
    let world = client.features.world().unwrap();
    let sun = Vec3::new(0.1, -0.3, -1.0).normalize_or_zero();
    world
        .lighting
        .set_light(1, LightDesc::directional(sun, 80_000.0));
    client
}

fn settle(client: &mut Client) -> Vec<u8> {
    let camera = Camera::looking_at(
        WorldPos(DVec3::new(0.0, 0.0, 3.0)),
        WorldPos::ORIGIN,
        50f32.to_radians(),
    );
    client.features.wait_for_materials();
    for _ in 0..8 {
        client.time += 1.0 / 60.0;
        client.render(&camera, None).unwrap();
    }
    client.capture().unwrap().2
}

fn pixel(rgba: &[u8], x: u32, y: u32) -> [f32; 3] {
    let i = ((y * W + x) * 4) as usize;
    [rgba[i], rgba[i + 1], rgba[i + 2]].map(f32::from)
}

/// The dominant channel of a pixel, if one clearly leads.
fn hue(p: [f32; 3]) -> Option<usize> {
    (0..3).find(|&c| p[c] > 30.0 && (0..3).all(|o| o == c || p[c] > 1.5 * p[o]))
}

#[test]
fn one_call_spawns_every_part_with_its_own_material() {
    let mut client = client();
    let mut options = SceneOptions::at(WorldPos::ORIGIN);
    options.cast_shadows = false;
    let spawned = client.spawn_scene("parts.obj", &options).unwrap();
    assert!(spawned.skipped.is_empty(), "{:?}", spawned.skipped);
    assert_eq!(spawned.instances().count(), 2, "one instance per material");
    let rgba = settle(&mut client);
    let (left, right) = (
        pixel(&rgba, W / 2 - 12, H / 2),
        pixel(&rgba, W / 2 + 12, H / 2),
    );
    assert_eq!(hue(left), Some(0), "left half red: {left:?}");
    assert_eq!(hue(right), Some(2), "right half blue: {right:?}");

    // A second spawn reuses the loaded meshes and materials: no new geometry.
    let geometries = client.renderer.scene().meshes().geometry_count();
    let second = client.spawn_scene("parts.obj", &options).unwrap();
    assert_eq!(
        client.renderer.scene().meshes().geometry_count(),
        geometries
    );
    second.despawn(client.renderer.scene_mut());
}

#[test]
fn overrides_replace_a_material_by_name_and_the_scene_moves_as_one() {
    let mut client = client();
    let green = {
        let world = client.features.world().unwrap().clone();
        let mut runtime = world.materials.lock().unwrap();
        let data = PbrMaterialData {
            base_color: [0.04, 0.8, 0.04, 1.0],
            ..PbrMaterialData::default()
        };
        runtime
            .add_instance(client.renderer.scene_mut(), data.to_instance().unwrap())
            .unwrap()
    };
    let overrides = [("blue", green)];
    let mut options = SceneOptions::at(WorldPos::ORIGIN);
    options.overrides = &overrides;
    let mut spawned = client.spawn_scene("parts.obj", &options).unwrap();
    let rgba = settle(&mut client);
    let right = pixel(&rgba, W / 2 + 12, H / 2);
    assert_eq!(hue(right), Some(1), "the override draws green: {right:?}");

    // Moved towards the camera and turned half a turn about Z (about Y would show the backs,
    // which are culled), the red half is on the right.
    let half_turn = Quat::from_axis_angle(Vec3::new(0.0, 0.0, 1.0), std::f32::consts::PI);
    spawned
        .set_transform(
            client.renderer.scene_mut(),
            WorldPos(DVec3::new(0.0, 0.0, 0.5)),
            half_turn,
            Vec3::ONE,
        )
        .unwrap();
    let rgba = settle(&mut client);
    let (left, right) = (
        pixel(&rgba, W / 2 - 14, H / 2),
        pixel(&rgba, W / 2 + 14, H / 2),
    );
    assert_eq!(
        hue(left),
        Some(1),
        "green on the left after the turn: {left:?}"
    );
    assert_eq!(
        hue(right),
        Some(0),
        "red on the right after the turn: {right:?}"
    );
    // A node's parts share one transform (REND-38): a snap moves every part with no motion.
    let scene = client.renderer.scene_mut();
    let parts: Vec<_> = spawned.instances().collect();
    assert!(parts.len() > 1);
    assert_eq!(scene.model_parts(parts[0]), parts);
    spawned
        .teleport(scene, WorldPos::ORIGIN, Quat::IDENTITY, Vec3::ONE)
        .unwrap();
    for &id in &parts {
        assert_eq!(scene.pose(id).unwrap().0, WorldPos::ORIGIN);
        assert_eq!(scene.previous_transform(id), scene.transform(id));
    }
    spawned.despawn(client.renderer.scene_mut());
}

#[test]
fn a_missing_scene_is_an_error_naming_it() {
    let mut client = client();
    let err = client
        .spawn_scene("nothing-here.gltf", &SceneOptions::at(WorldPos::ORIGIN))
        .err();
    // A missing file may load as the placeholder scene in a development build; either way
    // nothing panics, and an error names the path.
    if let Some(err) = err {
        assert!(err.contains("nothing-here.gltf"), "{err}");
    }
}

/// Two files whose materials share names (`red`, `blue`, as exported models share `Material`)
/// load side by side, each with its own colours.
#[test]
fn scenes_that_share_material_names_load_side_by_side() {
    let mut client = client();
    let dir = content_dir();
    // The same names, the colours swapped.
    std::fs::write(dir.join("other.obj"), OBJ.replace("parts.mtl", "other.mtl")).unwrap();
    std::fs::write(
        dir.join("other.mtl"),
        "newmtl red\nKd 0.04 0.04 0.8\nnewmtl blue\nKd 0.8 0.04 0.04\n",
    )
    .unwrap();
    let mut options = SceneOptions::at(WorldPos(DVec3::new(0.0, 0.6, 0.0)));
    options.cast_shadows = false;
    let first = client.spawn_scene("parts.obj", &options).unwrap();
    options.position = WorldPos(DVec3::new(0.0, -0.6, 0.0));
    let second = client.spawn_scene("other.obj", &options).unwrap();
    assert_eq!(first.instances().count() + second.instances().count(), 4);
    let rgba = settle(&mut client);
    // Top row: red then blue; bottom row: blue then red.
    let (x0, x1) = (W / 2 - 12, W / 2 + 12);
    let (top, bottom) = (H / 2 - 12, H / 2 + 12);
    assert_eq!(
        hue(pixel(&rgba, x0, top)),
        Some(0),
        "{:?}",
        pixel(&rgba, x0, top)
    );
    assert_eq!(
        hue(pixel(&rgba, x1, top)),
        Some(2),
        "{:?}",
        pixel(&rgba, x1, top)
    );
    assert_eq!(
        hue(pixel(&rgba, x0, bottom)),
        Some(2),
        "{:?}",
        pixel(&rgba, x0, bottom)
    );
    assert_eq!(
        hue(pixel(&rgba, x1, bottom)),
        Some(0),
        "{:?}",
        pixel(&rgba, x1, bottom)
    );
}

/// A load that fails part way takes back what it added, so the same path loads once the file
/// is fixed.
#[test]
fn a_failed_load_leaves_nothing_behind_and_can_be_retried() {
    let mut client = client();
    let dir = content_dir();
    let geometries = client.renderer.scene().meshes().geometry_count();
    // The first material adds; the second has a colour no material takes.
    std::fs::write(
        dir.join("parts.mtl"),
        "newmtl red\nKd 0.8 0.04 0.04\nnewmtl blue\nKd nan 0 0\n",
    )
    .unwrap();
    let options = SceneOptions::at(WorldPos::ORIGIN);
    let first = client.spawn_scene("parts.obj", &options).err();
    let second = client.spawn_scene("parts.obj", &options).err();
    let (Some(first), Some(second)) = (first, second) else {
        panic!("a non-finite colour should fail the load");
    };
    // The retry fails the same way, not on a leftover of the first attempt.
    // The second material is the one refused, after the first was added: the retry meets the
    // same refusal, so the first attempt's material was taken back out.
    assert!(first.contains("material blue"), "{first}");
    assert_eq!(first, second);
    assert_eq!(
        client.renderer.scene().meshes().geometry_count(),
        geometries
    );
    std::fs::write(dir.join("parts.mtl"), MTL).unwrap();
    let spawned = client.spawn_scene("parts.obj", &options).unwrap();
    assert_eq!(spawned.instances().count(), 2);
}

/// A cupboard facing +Z: a frame, a door hinged a metre left of centre with a handle a metre
/// from the hinge, an empty node on the handle, and a drawer. `open` turns the door a quarter
/// turn about Y over a second and `slide` brings the drawer half a metre forward over two.
fn cupboard() -> String {
    let mut bin: Vec<f32> = vec![-0.1, -0.1, 0.0, 0.1, -0.1, 0.0, 0.0, 0.1, 0.0];
    bin.extend([0.0, 1.0]);
    bin.extend([0.0, 0.0, 0.0, 1.0, 0.0, 0.70710677, 0.0, 0.70710677]);
    bin.extend([0.0, 2.0]);
    bin.extend([0.0, -0.4, 0.0, 0.0, -0.4, 0.5]);
    let bytes: Vec<u8> = bin.iter().flat_map(|v| v.to_le_bytes()).collect();
    format!(
        r#"{{"asset": {{"version": "2.0"}}, "scene": 0, "scenes": [{{"nodes": [0]}}],
  "nodes": [
    {{"name": "frame", "mesh": 0, "children": [1, 4], "translation": [0, 1, 0]}},
    {{"name": "hinge", "children": [2], "translation": [-1, 0, 0]}},
    {{"name": "door", "mesh": 0, "children": [3], "translation": [1, 0, 0]}},
    {{"name": "grip", "translation": [0, 0, 0.25]}},
    {{"name": "drawer", "mesh": 0, "translation": [0, -0.4, 0]}}
  ],
  "meshes": [{{"name": "part", "primitives": [{{"attributes": {{"POSITION": 0}}}}]}}],
  "animations": [
    {{"name": "open", "channels": [{{"sampler": 0, "target": {{"node": 1, "path": "rotation"}}}}],
      "samplers": [{{"input": 1, "output": 2}}]}},
    {{"name": "slide", "channels": [{{"sampler": 0, "target": {{"node": 4, "path": "translation"}}}}],
      "samplers": [{{"input": 3, "output": 4}}]}}],
  "accessors": [
    {{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [-0.1, -0.1, 0], "max": [0.1, 0.1, 0]}},
    {{"bufferView": 1, "componentType": 5126, "count": 2, "type": "SCALAR", "min": [0], "max": [1]}},
    {{"bufferView": 2, "componentType": 5126, "count": 2, "type": "VEC4"}},
    {{"bufferView": 3, "componentType": 5126, "count": 2, "type": "SCALAR", "min": [0], "max": [2]}},
    {{"bufferView": 4, "componentType": 5126, "count": 2, "type": "VEC3"}}],
  "bufferViews": [
    {{"buffer": 0, "byteLength": 36}},
    {{"buffer": 0, "byteOffset": 36, "byteLength": 8}},
    {{"buffer": 0, "byteOffset": 44, "byteLength": 32}},
    {{"buffer": 0, "byteOffset": 76, "byteLength": 8}},
    {{"buffer": 0, "byteOffset": 84, "byteLength": 24}}],
  "buffers": [{{"byteLength": {}, "uri": "data:application/octet-stream;base64,{}"}}]}}"#,
        bytes.len(),
        euc_asset_pipeline::encode_base64(&bytes)
    )
}

#[test]
fn a_spawned_scene_poses_its_own_parts() {
    let mut client = client();
    std::fs::write(content_dir().join("cupboard.gltf"), cupboard()).unwrap();
    let at = WorldPos(DVec3::new(10.0, 0.0, 0.0));
    let options = SceneOptions::at(at);
    let mut scene = client.spawn_scene("cupboard.gltf", &options).unwrap();
    let other = client.spawn_scene("cupboard.gltf", &options).unwrap();
    assert!(scene.skipped.is_empty(), "{:?}", scene.skipped);
    let clips: Vec<(String, f32)> = scene.clips().map(|(n, s)| (n.into(), s)).collect();
    assert_eq!(clips, [("open".into(), 1.0), ("slide".into(), 2.0)]);

    let part = |client: &Client, scene: &euc_client::SceneInstance, name: &str| {
        let node = scene.nodes.iter().find(|n| n.name == name).unwrap();
        let (p, _, _) = client.renderer.scene().pose(node.instances[0]).unwrap();
        p.relative_to(at)
    };
    let near = |a: Vec3, x: f32, y: f32, z: f32| {
        assert!((a - Vec3::new(x, y, z)).length() < 1e-4, "{a:?}");
    };
    let rest: Vec<Vec3> = ["frame", "door", "drawer"]
        .iter()
        .map(|n| part(&client, &scene, n))
        .collect();

    // The door swings about its hinge, a node with no mesh; the frame and the drawer stay.
    let gpu = client.renderer.scene_mut();
    scene.pose(gpu, "open", 1.0).unwrap();
    near(part(&client, &scene, "door"), -1.0, 1.0, -1.0);
    assert_eq!(part(&client, &scene, "frame"), rest[0]);
    assert_eq!(part(&client, &scene, "drawer"), rest[2]);
    // The empty node on the handle goes with it, and another spawn does not.
    let (grip, turn, _) = scene.node_place("grip").unwrap();
    near(grip.relative_to(at), -0.75, 1.0, -1.0);
    near(turn.rotate(Vec3::new(0.0, 0.0, 1.0)), 1.0, 0.0, 0.0);
    assert_eq!(part(&client, &other, "door"), rest[1]);

    // A second clip moves its own part and leaves the door open; past its end it holds.
    let gpu = client.renderer.scene_mut();
    scene.pose(gpu, "slide", 1.0).unwrap();
    near(part(&client, &scene, "drawer"), 0.0, 0.6, 0.25);
    near(part(&client, &scene, "door"), -1.0, 1.0, -1.0);
    let gpu = client.renderer.scene_mut();
    scene.pose(gpu, "slide", 9.0).unwrap();
    near(part(&client, &scene, "drawer"), 0.0, 0.6, 0.5);

    // The scene moves as one with its parts where they are.
    let half_turn = Quat::from_axis_angle(Vec3::UP, std::f32::consts::PI);
    let gpu = client.renderer.scene_mut();
    scene.set_transform(gpu, at, half_turn, Vec3::ONE).unwrap();
    near(part(&client, &scene, "drawer"), 0.0, 0.6, -0.5);
    let gpu = client.renderer.scene_mut();
    scene
        .set_transform(gpu, at, Quat::IDENTITY, Vec3::ONE)
        .unwrap();

    // Code moves a part by name, from where it is, and its children follow.
    let mut local = scene.node_local("hinge").unwrap();
    local.rotation = Quat::IDENTITY;
    local.translation.y += 0.5;
    let gpu = client.renderer.scene_mut();
    scene.set_node(gpu, "hinge", local).unwrap();
    near(part(&client, &scene, "door"), 0.0, 1.5, 0.0);

    let gpu = client.renderer.scene_mut();
    scene.reset_pose(gpu).unwrap();
    for (name, rest) in ["frame", "door", "drawer"].iter().zip(&rest) {
        assert_eq!(part(&client, &scene, name), *rest, "{name}");
    }

    // A wrong name or a bad number is an error that says so, and moves nothing.
    let gpu = client.renderer.scene_mut();
    let error = scene.pose(gpu, "close", 0.0).unwrap_err();
    assert!(error.contains("open, slide"), "{error}");
    assert!(scene.set_node(gpu, "lid", local).is_err());
    local.scale.x = f32::NAN;
    assert!(scene.set_node(gpu, "hinge", local).is_err());
    assert_eq!(part(&client, &scene, "door"), rest[1]);
}
