//! WPART-28: `eucalyptus-cook world hlod` cooks a world's HLOD through the project's cook
//! cache, and reports why each proxy it cooks again was cooked.

use std::path::{Path, PathBuf};
use std::process::Command;

/// A scratch project that is removed when the test ends.
struct Project(PathBuf);

impl Project {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("euc-world-cmd-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("content/props")).unwrap();
        std::fs::write(dir.join("content/props/box.obj"), box_obj(1.0)).unwrap();
        std::fs::write(dir.join("content/props/tall.obj"), box_obj(3.0)).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A closed box `height` metres tall, two metres across: generated, no content.
fn box_obj(height: f32) -> String {
    let mut text = String::from("o box\n");
    for (x, y, z) in [
        (-1.0, 0.0, -1.0),
        (1.0, 0.0, -1.0),
        (1.0, 0.0, 1.0),
        (-1.0, 0.0, 1.0),
        (-1.0, 1.0, -1.0),
        (1.0, 1.0, -1.0),
        (1.0, 1.0, 1.0),
        (-1.0, 1.0, 1.0),
    ] {
        text.push_str(&format!("v {x} {} {z}\n", y * height));
    }
    for face in [
        [1, 3, 2],
        [1, 4, 3],
        [5, 6, 7],
        [5, 7, 8],
        [1, 2, 6],
        [1, 6, 5],
        [2, 3, 7],
        [2, 7, 6],
        [3, 4, 8],
        [3, 8, 7],
        [4, 1, 5],
        [4, 5, 8],
    ] {
        text.push_str(&format!("f {} {} {}\n", face[0], face[1], face[2]));
    }
    text
}

/// A world of `count` objects in the leaf cells around (512, 512) of the default grid, the
/// first at `x0` metres along X.
fn world_file(count: u32, x0: f64) -> String {
    let mut objects = String::new();
    for i in 0..count {
        let (cx, cz) = (512 + i % 4, 512 + i / 4);
        let x = if i == 0 {
            x0
        } else {
            f64::from(cx - 512) * 128.0 + 40.0
        };
        let z = f64::from(cz - 512) * 128.0 + 40.0;
        let mesh = if i % 2 == 0 {
            "props/box.obj"
        } else {
            "props/tall.obj"
        };
        objects.push_str(&format!(
            "(guid: {}, cell: (0, {cx}, {cz}, 0), mesh: {mesh:?}, position: ({x:?}, 0.0, {z:?})),\n",
            i + 1
        ));
    }
    format!("(world: \"e0c41157\", objects: [\n{objects}])\n")
}

fn hlod(project: &Project, world: &str) -> Vec<String> {
    let file = project.path().join("world.hlod.ron");
    std::fs::write(&file, world).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_eucalyptus-cook-world"))
        .arg("hlod")
        .arg("--project")
        .arg(project.path())
        .arg("--world")
        .arg(&file)
        .arg("--out")
        .arg(project.path().join("out"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    stdout.lines().map(str::to_string).collect()
}

#[test]
fn a_world_cooked_twice_is_all_cache_hits_and_an_edit_says_why() {
    let project = Project::new("twice");
    let first = hlod(&project, &world_file(8, 40.0));
    let summary = &first[0];
    assert!(summary.starts_with("world e0c41157 hlod: "), "{first:?}");
    let rebuilt: Vec<&String> = first.iter().filter(|l| l.starts_with("rebuilt ")).collect();
    assert!(!rebuilt.is_empty(), "{first:?}");
    assert!(rebuilt.iter().all(|l| l.ends_with(": new")), "{first:?}");
    assert!(summary.contains("cache 0 hits"), "{first:?}");
    // The proxies were written.
    let written = std::fs::read_dir(project.path().join("out"))
        .unwrap()
        .count();
    assert!(written >= 2, "{written}");

    // Nothing changed: every step from the cache, nothing rebuilt.
    let second = hlod(&project, &world_file(8, 40.0));
    assert_eq!(second.len(), 1, "{second:?}");
    assert!(second[0].contains(" 0 rebuilt"), "{second:?}");
    assert!(!second[0].contains("cache 0 hits"), "{second:?}");

    // One object moved: its proxy for its objects, the ones above it for their child.
    let third = hlod(&project, &world_file(8, 60.0));
    let rebuilt: Vec<&String> = third.iter().filter(|l| l.starts_with("rebuilt ")).collect();
    assert!(
        rebuilt
            .iter()
            .any(|l| l.ends_with(": its objects or settings changed")),
        "{third:?}"
    );
    assert!(
        rebuilt
            .iter()
            .any(|l| l.contains(": child proxies changed:")),
        "{third:?}"
    );
    assert!(!rebuilt.iter().any(|l| l.ends_with(": new")), "{third:?}");

    // The cache cleared under the same world: the same inputs, not cached.
    std::fs::remove_dir_all(project.path().join(".eucalyptus/ddc")).unwrap();
    let fourth = hlod(&project, &world_file(8, 60.0));
    let rebuilt: Vec<&String> = fourth
        .iter()
        .filter(|l| l.starts_with("rebuilt "))
        .collect();
    assert!(!rebuilt.is_empty(), "{fourth:?}");
    assert!(
        rebuilt
            .iter()
            .all(|l| l.ends_with(": same inputs, not in the cache")),
        "{fourth:?}"
    );
}

#[test]
fn a_bad_world_file_fails_the_command_with_a_reason() {
    let project = Project::new("bad");
    let file = project.path().join("world.hlod.ron");
    for (world, why) in [
        ("(world: \"e0c41157\", objects: [(guid: 1, cell: (0, 512, 512, 0), mesh: \"props/none.obj\", position: (0.0, 0.0, 0.0))])", "cooked no mesh"),
        ("(world: \"not hex\", objects: [])", "not a hex asset id"),
        ("(world: \"e0c41157\", objects: [], extra: 1)", "extra"),
    ] {
        std::fs::write(&file, world).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_eucalyptus-cook-world"))
            .args(["hlod", "--project"])
            .arg(project.path())
            .arg("--world")
            .arg(&file)
            .output()
            .unwrap();
        assert!(!out.status.success());
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(why), "{stderr}");
    }
}
