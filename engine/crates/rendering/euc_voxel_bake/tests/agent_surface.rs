//! VOX-10: the `voxel_*` tools over a scratch project. A bake through `voxel_bake` gives the
//! bytes the cook writes, inspect and preview read the baked field, `voxel_edit` reports the
//! chunks an edit list dirties without writing, and paths stay inside the project.

#![cfg(feature = "tools")]

mod common;

use std::path::{Path, PathBuf};

use common::*;
use euc_agent_surface::{AgentSurface, Args, CallContext, ToolError, ToolOutput};
use euc_asset_db::{AssetDb, DbSettings};
use euc_asset_pipeline::{decode_png, Cooker, PipelineSettings};
use euc_voxel::{encode_edits, quad_count, BakedVoxels, EditOp, EditShape, VoxelEdit};
use euc_voxel_bake::{
    HeightSource, VoxelBakeGenerator, VoxelBakeSpec, VoxelSurface, MAX_JSON_EDITS,
    MAX_PREVIEW_BYTES,
};
use serde_json::{json, Value};

const BAKE: &str = "content/maps/field.voxbake.ron";
const BAKED: &str = "content/maps/field.voxbaked";

fn project(name: &str) -> PathBuf {
    let root = scratch(name);
    for (path, bytes) in files(0) {
        let full = root.join("content").join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, bytes).unwrap();
    }
    let mut spec = VoxelBakeSpec::new("field", COLOUR, HeightSource::Alpha { height: 2 });
    spec.chunk_size = 16;
    spec.lod_levels = 2;
    std::fs::write(root.join(BAKE), spec.to_ron()).unwrap();
    root
}

fn call(surface: &mut VoxelSurface, tool: &str, args: Value) -> Result<ToolOutput, ToolError> {
    surface.call(tool, Args(&args), &CallContext::new("test"))
}

fn value(surface: &mut VoxelSurface, tool: &str, args: Value) -> Value {
    call(surface, tool, args.clone())
        .unwrap_or_else(|e| panic!("{tool} {args}: {e}"))
        .value
}

fn invalid(result: Result<ToolOutput, ToolError>, pointer: &str) {
    match result {
        Err(ToolError::InvalidInput { pointer: p, .. }) => assert_eq!(p, pointer),
        other => panic!("expected invalid input at {pointer}, got {other:?}"),
    }
}

/// Runs the cook's source generators, which write the baked file beside the bake file.
fn cook(root: &Path) {
    let settings = PipelineSettings {
        local_parallelism: 2,
        ddc_local_max_gb: 1,
        ..PipelineSettings::default()
    };
    let content = root.join("content");
    let mut cooker = Cooker::with_settings(root, &content, settings).expect("opens");
    cooker.add_generator(Box::new(VoxelBakeGenerator::new()));
    let mut db = AssetDb::open(&content, DbSettings::default()).expect("opens");
    let report = cooker.generate_sources(&mut db).expect("generates");
    assert!(report.errors.is_empty(), "{:?}", report.errors);
}

#[test]
fn a_bake_through_the_tool_is_the_cooks_bake() {
    let root = project("tool-bake");
    let mut surface = VoxelSurface::new(&root);

    let bake_file = value(&mut surface, "voxel_inspect", json!({ "path": BAKE }));
    assert_eq!(bake_file["kind"], "bake_file");
    assert_eq!(bake_file["baked"], false);
    assert_eq!(bake_file["baked_path"], BAKED);
    assert_eq!(bake_file["inputs"], json!([COLOUR]));
    assert_eq!(bake_file["spec"]["chunk_size"], 16);

    let first = value(&mut surface, "voxel_bake", json!({ "path": BAKE }));
    assert_eq!(first["cache_hit"], false);
    assert_eq!(first["baked_on_disk"], "missing");
    assert_eq!(first["field"]["width"], W);
    assert_eq!(first["field"]["height"], H);
    assert_eq!(
        first["field"]["chunks"],
        json!([W.div_ceil(16), H.div_ceil(16)])
    );
    assert!(
        !root.join(BAKED).exists(),
        "voxel_bake writes no project file"
    );

    // The cook reads the cache the tool filled and writes the same bytes.
    cook(&root);
    let again = value(&mut surface, "voxel_bake", json!({ "path": BAKE }));
    assert_eq!(again["cache_hit"], true);
    assert_eq!(again["key"], first["key"]);
    assert_eq!(again["baked_on_disk"], "same");
    let bytes = std::fs::read(root.join(BAKED)).unwrap();
    assert_eq!(again["bytes"], bytes.len());

    // Inspect reads the same field, its levels counted from the meshes.
    let baked = BakedVoxels::decode(&bytes).unwrap();
    let field = value(&mut surface, "voxel_inspect", json!({ "path": BAKED }));
    assert_eq!(field["kind"], "baked_field");
    assert_eq!(field["lod_levels"], 2);
    assert_eq!(field["levels"].as_array().unwrap().len(), 3);
    let quads: usize = baked.chunks.iter().map(|c| quad_count(&c.meshes[0])).sum();
    assert_eq!(field["levels"][0]["quads"], quads);
    assert_eq!(field["levels"][0]["max_error_m"], 0.0);
    assert_eq!(field["atlas"]["images"].as_array().unwrap().len(), 3);
    assert_eq!(field["chunks"], first["field"]["chunks"]);
    let holes = field["holes"].as_u64().unwrap();
    assert!(holes > 0, "the fixture's clear bands are holes");
    assert_eq!(field["columns"].as_u64().unwrap() + holes, u64::from(W * H));

    // A stale baked file is reported as stale.
    let mut spec =
        VoxelBakeSpec::from_ron(&std::fs::read_to_string(root.join(BAKE)).unwrap()).unwrap();
    spec.chunk_size = 8;
    std::fs::write(root.join(BAKE), spec.to_ron()).unwrap();
    let changed = value(&mut surface, "voxel_bake", json!({ "path": BAKE }));
    assert_eq!(changed["cache_hit"], false);
    assert_eq!(changed["baked_on_disk"], "stale");
    assert_eq!(
        std::fs::read(root.join(BAKED)).unwrap(),
        bytes,
        "still not written"
    );
}

#[test]
fn previews_read_the_baked_atlas() {
    let root = project("tool-preview");
    cook(&root);
    let mut surface = VoxelSurface::new(&root);
    let bytes = std::fs::read(root.join(BAKED)).unwrap();
    let baked = BakedVoxels::decode(&bytes).unwrap();

    let whole = call(&mut surface, "voxel_preview", json!({ "path": BAKED })).unwrap();
    assert_eq!(whole.value["width"], W);
    let image = decode_png(&whole.images[0].bytes).unwrap();
    assert_eq!((image.width, image.height), (W, H));
    assert_eq!(image.rgba, baked.atlas.texels(baked.atlas.rects[0]));

    let chunk = call(
        &mut surface,
        "voxel_preview",
        json!({ "path": BAKED, "chunk": [4, 2] }),
    )
    .unwrap();
    let image = decode_png(&chunk.images[0].bytes).unwrap();
    // The last column and row of chunks are cut by the field's edge.
    assert_eq!((image.width, image.height), (W - 64, H - 32));

    let coarse = call(
        &mut surface,
        "voxel_preview",
        json!({ "path": BAKED, "level": 2 }),
    )
    .unwrap();
    let r = baked.atlas.rects[2];
    assert_eq!(coarse.value["width"], r[2]);
    assert_eq!(
        decode_png(&coarse.images[0].bytes).unwrap().rgba,
        baked.atlas.texels(r)
    );

    let heights = call(
        &mut surface,
        "voxel_preview",
        json!({ "path": BAKED, "view": "height" }),
    )
    .unwrap();
    let image = decode_png(&heights.images[0].bytes).unwrap();
    for (i, px) in image.rgba.chunks(4).enumerate() {
        let (x, y) = ((i as u32 % W) as i64, (i as u32 / W) as i64);
        assert_eq!(
            px[3] == 0,
            baked.field.get(x, y).is_none(),
            "a hole is clear at {x},{y}"
        );
    }

    invalid(
        call(
            &mut surface,
            "voxel_preview",
            json!({ "path": BAKED, "level": 3 }),
        ),
        "/level",
    );
    invalid(
        call(
            &mut surface,
            "voxel_preview",
            json!({ "path": BAKED, "level": 1, "chunk": [0, 0] }),
        ),
        "/chunk",
    );
    invalid(
        call(
            &mut surface,
            "voxel_preview",
            json!({ "path": BAKED, "chunk": [5, 0] }),
        ),
        "/chunk",
    );
    invalid(
        call(
            &mut surface,
            "voxel_preview",
            json!({ "path": BAKED, "view": "x" }),
        ),
        "/view",
    );
    invalid(
        call(&mut surface, "voxel_preview", json!({ "path": BAKE })),
        "/path",
    );
}

#[test]
fn an_edit_list_reports_its_dirty_chunks_and_writes_nothing() {
    let root = project("tool-edit");
    cook(&root);
    let mut surface = VoxelSurface::new(&root);
    let before = std::fs::read(root.join(BAKED)).unwrap();

    // A rectangle across four chunks and a pixel in a fifth.
    let json_edits = json!([
        { "rect": [10, 10, 12, 12], "raise": 3 },
        { "pixel": [40, 40], "set": 5 },
    ]);
    let out = value(
        &mut surface,
        "voxel_edit",
        json!({ "path": BAKED, "edits": json_edits }),
    );
    assert_eq!(out["edits"], 2);
    assert_eq!(
        out["chunks"],
        json!([[0, 0], [1, 0], [0, 1], [1, 1], [2, 2]])
    );
    assert_eq!(out["dirtied"], 5);
    assert_eq!(out["written"], false);
    assert!(out["changed_pixels"].as_u64().unwrap() > 0);

    // The same list as MVED bytes gives the same answer.
    let edits = [
        VoxelEdit {
            shape: EditShape::Rect {
                rect: [10, 10, 12, 12],
            },
            op: EditOp::Raise(3),
        },
        VoxelEdit::set(40, 40, Some(5)),
    ];
    let hex: String = encode_edits(&edits)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let same = value(
        &mut surface,
        "voxel_edit",
        json!({ "path": BAKED, "mved": hex }),
    );
    assert_eq!(same, out);

    // A paint changes texels only, in the chunk it falls in.
    let paint = value(
        &mut surface,
        "voxel_edit",
        json!({ "path": BAKED, "edits": [{ "disc": [20, 5], "radius": 2, "paint": [1, 2, 3, 255] }] }),
    );
    assert_eq!(paint["chunks"], json!([[1, 0]]));

    assert_eq!(std::fs::read(root.join(BAKED)).unwrap(), before);

    for (edits, pointer) in [
        (json!([]), "/edits"),
        (json!([{ "raise": 1 }]), "/edits/0"),
        (json!([{ "pixel": [0, 0] }]), "/edits/0"),
        (
            json!([{ "pixel": [0, 0], "rect": [0, 0, 1, 1], "raise": 1 }]),
            "/edits/0",
        ),
        (
            json!([{ "pixel": [0, 0], "raise": 40000 }]),
            "/edits/0/raise",
        ),
        (
            json!([{ "pixel": [0, 0], "paint": [0, 0, 0, 256] }]),
            "/edits/0/paint/3",
        ),
    ] {
        invalid(
            call(
                &mut surface,
                "voxel_edit",
                json!({ "path": BAKED, "edits": edits }),
            ),
            pointer,
        );
    }
    invalid(
        call(
            &mut surface,
            "voxel_edit",
            json!({ "path": BAKED, "mved": "abc" }),
        ),
        "/mved",
    );
    invalid(
        call(
            &mut surface,
            "voxel_edit",
            json!({ "path": BAKED, "mved": "00ff" }),
        ),
        "/mved",
    );
    invalid(
        call(&mut surface, "voxel_edit", json!({ "path": BAKED })),
        "/edits",
    );
}

#[test]
fn paths_stay_inside_the_project() {
    let root = project("tool-paths");
    let mut surface = VoxelSurface::new(&root);
    invalid(
        call(
            &mut surface,
            "voxel_inspect",
            json!({ "path": "../x.voxbaked" }),
        ),
        "/path",
    );
    invalid(
        call(
            &mut surface,
            "voxel_inspect",
            json!({ "path": "/etc/x.voxbaked" }),
        ),
        "/path",
    );
    assert!(matches!(
        call(
            &mut surface,
            "voxel_inspect",
            json!({ "path": "content/none.voxbaked" })
        ),
        Err(ToolError::NotFound { .. })
    ));
    invalid(
        call(
            &mut surface,
            "voxel_bake",
            json!({ "path": BAKE, "content": ".." }),
        ),
        "/content",
    );

    // A bake file whose image leaves the content folder is refused, not read.
    let outside = root.join("secret.png");
    std::fs::write(&outside, png(2, 2, &[255; 16])).unwrap();
    let spec = VoxelBakeSpec::new("leak", "../secret.png", HeightSource::Alpha { height: 1 });
    std::fs::write(root.join("content/maps/leak.voxbake.ron"), spec.to_ron()).unwrap();
    match call(
        &mut surface,
        "voxel_bake",
        json!({ "path": "content/maps/leak.voxbake.ron" }),
    ) {
        Err(ToolError::Failed(message)) => assert!(message.contains("without `..`"), "{message}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn previews_past_the_budget_are_refused() {
    assert_eq!(
        MAX_PREVIEW_BYTES,
        4 * 1024 * 1024,
        "the asset preview's cap"
    );
    let root = project("tool-preview-cap");
    cook(&root);
    // A budget one byte short of the whole field's texels.
    let mut surface = VoxelSurface::new(&root).with_preview_budget(u64::from(W * H * 4) - 1);
    for args in [
        json!({ "path": BAKED }),
        json!({ "path": BAKED, "view": "height" }),
    ] {
        match call(&mut surface, "voxel_preview", args) {
            Err(ToolError::Failed(message)) => {
                assert!(message.contains("`chunk`"), "{message}");
                assert!(message.contains("`level`"), "{message}");
            }
            other => panic!("expected a refusal, got {other:?}"),
        }
    }
    // One chunk and a coarse level fit.
    let chunk = call(
        &mut surface,
        "voxel_preview",
        json!({ "path": BAKED, "chunk": [0, 0] }),
    )
    .unwrap();
    assert_eq!(chunk.value["width"], 16);
    call(
        &mut surface,
        "voxel_preview",
        json!({ "path": BAKED, "level": 1 }),
    )
    .unwrap();
    // The budget only lowers the cap.
    let mut raised = VoxelSurface::new(&root).with_preview_budget(u64::MAX);
    call(&mut raised, "voxel_preview", json!({ "path": BAKED })).unwrap();
}

#[test]
fn an_mved_list_is_capped_like_a_json_list() {
    let root = project("tool-edit-cap");
    cook(&root);
    let mut surface = VoxelSurface::new(&root);
    let hex = |count: usize| -> String {
        let edits: Vec<VoxelEdit> = (0..count)
            .map(|i| VoxelEdit::set(i as u32 % W, 0, Some(1)))
            .collect();
        encode_edits(&edits)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    };
    let most = value(
        &mut surface,
        "voxel_edit",
        json!({ "path": BAKED, "mved": hex(MAX_JSON_EDITS) }),
    );
    assert_eq!(most["edits"], MAX_JSON_EDITS);
    for count in [0, MAX_JSON_EDITS + 1] {
        invalid(
            call(
                &mut surface,
                "voxel_edit",
                json!({ "path": BAKED, "mved": hex(count) }),
            ),
            "/mved",
        );
    }
    let too_many: Vec<Value> = (0..=MAX_JSON_EDITS)
        .map(|_| json!({ "pixel": [0, 0], "raise": 1 }))
        .collect();
    invalid(
        call(
            &mut surface,
            "voxel_edit",
            json!({ "path": BAKED, "edits": too_many }),
        ),
        "/edits",
    );
}

/// A baked field beside a bake file that links out of the project is not followed: the bake
/// reports it missing, inspect reports no baked field, and reading it is refused. A link that
/// stays inside the project is followed.
#[cfg(unix)]
#[test]
fn a_baked_link_out_of_the_project_is_not_followed() {
    use std::os::unix::fs::symlink;

    let root = project("tool-link");
    cook(&root);
    let mut surface = VoxelSurface::new(&root);
    let bytes = std::fs::read(root.join(BAKED)).unwrap();

    // Inside the project: followed, and the same bytes.
    let inside = root.join("content/maps/copy.bin");
    std::fs::write(&inside, &bytes).unwrap();
    std::fs::remove_file(root.join(BAKED)).unwrap();
    symlink(&inside, root.join(BAKED)).unwrap();
    let out = value(&mut surface, "voxel_bake", json!({ "path": BAKE }));
    assert_eq!(out["baked_on_disk"], "same");
    let bake_file = value(&mut surface, "voxel_inspect", json!({ "path": BAKE }));
    assert_eq!(bake_file["baked"], true);

    // Out of the project, with the bake's own bytes: following it would answer `same`.
    let outside = scratch("tool-link-outside").join("field.voxbaked");
    std::fs::write(&outside, &bytes).unwrap();
    std::fs::remove_file(root.join(BAKED)).unwrap();
    symlink(&outside, root.join(BAKED)).unwrap();
    let out = value(&mut surface, "voxel_bake", json!({ "path": BAKE }));
    assert_eq!(out["baked_on_disk"], "missing");
    let bake_file = value(&mut surface, "voxel_inspect", json!({ "path": BAKE }));
    assert_eq!(bake_file["baked"], false);
    for tool in ["voxel_inspect", "voxel_preview"] {
        invalid(call(&mut surface, tool, json!({ "path": BAKED })), "/path");
    }
}

/// A FIFO where a file is expected is refused without being opened, so no call blocks on it:
/// as the baked field beside a bake file, as a baked field read directly, and as a bake's image.
#[cfg(unix)]
#[test]
fn a_fifo_is_refused_without_blocking() {
    let root = project("tool-fifo");
    let mkfifo = |path: &Path| {
        let status = std::process::Command::new("mkfifo")
            .arg(path)
            .status()
            .expect("mkfifo runs");
        assert!(status.success(), "mkfifo {}", path.display());
    };
    mkfifo(&root.join(BAKED));
    let mut surface = VoxelSurface::new(&root);

    let out = value(&mut surface, "voxel_bake", json!({ "path": BAKE }));
    assert_eq!(out["baked_on_disk"], "missing");
    let bake_file = value(&mut surface, "voxel_inspect", json!({ "path": BAKE }));
    assert_eq!(bake_file["baked"], false);
    for tool in ["voxel_inspect", "voxel_preview"] {
        invalid(call(&mut surface, tool, json!({ "path": BAKED })), "/path");
    }

    mkfifo(&root.join("content/maps/pipe.png"));
    let spec = VoxelBakeSpec::new("pipe", "maps/pipe.png", HeightSource::Alpha { height: 1 });
    std::fs::write(root.join("content/maps/pipe.voxbake.ron"), spec.to_ron()).unwrap();
    match call(
        &mut surface,
        "voxel_bake",
        json!({ "path": "content/maps/pipe.voxbake.ron" }),
    ) {
        Err(ToolError::Failed(message)) => {
            assert!(message.contains("not a regular file"), "{message}")
        }
        other => panic!("{other:?}"),
    }
}
