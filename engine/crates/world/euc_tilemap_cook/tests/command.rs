//! `eucalyptus-cook tilemap` (TILE-18) over a scratch project of generated maps.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use euc_tilemap::{ChunkedMap, TileMapAsset, WORLD_MAPS_LAYER};

struct Project(PathBuf);

impl Project {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("euc-tilemap-cmd-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("content/maps")).unwrap();
        let project = Self(dir);
        project.write(
            "content/maps/t.tsx",
            r#"<tileset name="t" tilewidth="8" tileheight="8" tilecount="2" columns="2"><image source="t.png"/><tile id="1" type="wall"/></tileset>"#,
        );
        for (name, cells) in [("a", "1,2,1,2"), ("b", "2,2,1,1")] {
            project.write(
                &format!("content/maps/{name}.tmx"),
                &format!(
                    r#"<map orientation="orthogonal" width="2" height="2" tilewidth="8" tileheight="8"><tileset firstgid="1" source="t.tsx"/><layer name="g" width="2" height="2"><data encoding="csv">{cells}</data></layer></map>"#
                ),
            );
        }
        project.write(
            "content/maps/all.world",
            r#"{"type": "world", "maps": [{"fileName": "a.tmx", "x": 0, "y": 0}, {"fileName": "b.tmx", "x": 16, "y": 0}]}"#,
        );
        project.write(
            "content/maps/p.ldtk",
            r#"{"defs": {"tilesets": []}, "worldLayout": "LinearHorizontal", "levels": [
              {"identifier": "One", "pxWid": 8, "pxHei": 8, "layerInstances": [
                {"__identifier": "W", "__type": "IntGrid", "__cWid": 1, "__cHei": 1, "__gridSize": 8, "intGridCsv": [1]}]},
              {"identifier": "Two", "pxWid": 8, "pxHei": 8, "layerInstances": [
                {"__identifier": "W", "__type": "IntGrid", "__cWid": 1, "__cHei": 1, "__gridSize": 8, "intGridCsv": [2]}]}]}"#,
        );
        project
    }

    fn write(&self, path: &str, text: &str) {
        std::fs::write(self.0.join(path), text).unwrap();
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_eucalyptus-cook-tilemap"))
            .args(&args[..1])
            .arg("--project")
            .arg(&self.0)
            .args(&args[1..])
            .output()
            .unwrap()
    }

    /// The command's last line of output, once it has succeeded.
    fn cook(&self, args: &[&str]) -> String {
        let out = self.run(args);
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let errors = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{args:?}: {text}\n{errors}");
        text.lines().last().unwrap().to_string()
    }

    fn chunked(&self, path: &str) -> TileMapAsset {
        ChunkedMap::load_whole(&std::fs::read(self.0.join(path)).unwrap()).unwrap()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_command_cooks_maps_and_worlds() {
    let p = Project::new("cooks");
    p.write("marks.ron", r#"(tile_flags: {"wall": 4})"#);
    let marks = p.0.join("marks.ron");
    let marks = marks.to_str().unwrap();
    p.cook(&["import", "--map", "maps/a.tmx", "--options", marks]);
    let text = std::fs::read_to_string(p.0.join("content/maps/a.tilemap.ron")).unwrap();
    assert_eq!(
        TileMapAsset::from_ron(&text).unwrap().tilesets[0].flags,
        [0, 4]
    );

    let chunks = [
        "chunks",
        "--map",
        "maps/all.world",
        "--min-layer-cells",
        "1",
        "--chunk-cells",
        "16",
    ];
    let line = p.cook(&chunks);
    assert!(line.contains("4x2 cells, 1 of 1 layers stream"), "{line}");
    assert!(line.ends_with(", cooked"), "{line}");
    let world = p.chunked("content/maps/all.tilechunks");
    assert_eq!(world.map.layers[0].tiles.tiles, [0, 1, 1, 1, 0, 1, 0, 0]);
    assert_eq!(
        world.map.object_layer(WORLD_MAPS_LAYER).unwrap().objects[1].name,
        "maps/b.tmx"
    );
    // The same again is a hit; an edit to one map of the world is not.
    assert!(p.cook(&chunks).ends_with("from the cache"));
    let b = std::fs::read_to_string(p.0.join("content/maps/b.tmx")).unwrap();
    p.write("content/maps/b.tmx", &b.replace("2,2,1,1", "1,1,1,1"));
    assert!(p.cook(&chunks).ends_with(", cooked"));

    // An LDtk project is a world with no level named, and one level with one.
    p.cook(&["chunks", "--map", "maps/p.ldtk"]);
    assert_eq!(
        p.chunked("content/maps/p.tilechunks").values[0].values,
        [1, 2]
    );
    p.cook(&["chunks", "--map", "maps/p.ldtk", "--level", "Two"]);
    assert_eq!(
        p.chunked("content/maps/p_Two.tilechunks").values[0].values,
        [2]
    );
    let out = p.0.join("two.tilemap.ron");
    p.cook(&[
        "import",
        "--map",
        "maps/p.ldtk",
        "--level",
        "Two",
        "--out",
        out.to_str().unwrap(),
    ]);
    assert!(out.is_file());
}

fn fails(p: &Project, args: &[&str], code: i32, reason: &str) {
    let out = p.run(args);
    let errors = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(code), "{args:?}: {errors}");
    assert!(errors.contains(reason), "{args:?}: {errors}");
}

#[test]
fn bad_commands_fail_with_a_reason_and_write_nothing() {
    let p = Project::new("bad");
    fails(&p, &["paint"], 64, "usage:");
    fails(&p, &["import"], 64, "--map");
    fails(
        &p,
        &["import", "--map", "maps/a.tmx", "--chunk-cells", "16"],
        64,
        "--chunk-cells",
    );
    fails(
        &p,
        &["chunks", "--map", "maps/a.tmx", "--chunk-cells", "20"],
        64,
        "20 cells",
    );
    fails(
        &p,
        &[
            "chunks",
            "--map",
            "maps/p.ldtk",
            "--level",
            "One",
            "--world",
            "W",
        ],
        64,
        "give one",
    );
    fails(
        &p,
        &["import", "--map", "maps/all.world"],
        1,
        "cooks as a world",
    );
    fails(&p, &["import", "--map", "maps/p.ldtk"], 1, "names a level");
    fails(
        &p,
        &["chunks", "--map", "maps/a.tmx", "--world", "W"],
        1,
        "no worlds",
    );
    fails(
        &p,
        &["chunks", "--map", "maps/gone.world"],
        1,
        "maps/gone.world",
    );
    fails(&p, &["chunks", "--map", "../a.tmx"], 1, "a.tmx");
    p.write("marks.ron", "(walls: 1)");
    let marks = p.0.join("marks.ron");
    fails(
        &p,
        &[
            "import",
            "--map",
            "maps/a.tmx",
            "--options",
            marks.to_str().unwrap(),
        ],
        1,
        "marks.ron",
    );
    assert!(cooked(&p.0.join("content/maps")).is_empty());
}

fn cooked(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".tilechunks") || n.ends_with(".tilemap.ron"))
        .collect()
}
