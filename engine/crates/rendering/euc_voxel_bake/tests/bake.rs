//! VOX-06: the bake step gives the same bytes on every worker count, is cached, is keyed on what
//! the bake file says rather than how it is written, and is exactly `euc_voxel::bake_field`.

mod common;

use common::*;
use euc_voxel::{bake_field, BakedVoxels, HeightField, PixelImage, VoxelParams};
use euc_voxel_bake::{Channel, HeightSource, VoxelBakeError, VoxelBakeSpec, VoxelBaker};

fn alpha_spec() -> VoxelBakeSpec {
    let mut spec = VoxelBakeSpec::new("field", COLOUR, HeightSource::Alpha { height: 3 });
    spec.chunk_size = 16;
    spec.voxel_size = 0.25;
    spec.step = 0.5;
    spec
}

fn map_spec() -> VoxelBakeSpec {
    let mut spec = alpha_spec();
    spec.heights = HeightSource::Map {
        image: HEIGHTS.into(),
        channel: Channel::G,
        scale: 2,
        hole: Some(9),
    };
    spec
}

fn decode(bytes: &[u8]) -> BakedVoxels {
    BakedVoxels::decode(bytes).expect("a baked field")
}

#[test]
fn a_bake_is_the_same_on_any_worker_count() {
    let files = files(0);
    let read = reader(&files);
    for spec in [alpha_spec(), map_spec()] {
        let bytes: Vec<Vec<u8>> = [1, 2, 3, 8]
            .iter()
            .map(|&workers| {
                let runner = runner("workers", workers);
                let baked = VoxelBaker::new(&runner).bake(&spec, &read).expect("bakes");
                assert!(!baked.cache_hit);
                baked.bytes
            })
            .collect();
        assert!(bytes.windows(2).all(|w| w[0] == w[1]), "{:?}", spec.heights);
        let runner = runner("double", 3);
        assert!(VoxelBaker::new(&runner)
            .double_cook(&spec, &read)
            .expect("cooks"));
    }
}

#[test]
fn the_bake_is_bake_field() {
    let files = files(0);
    let runner = runner("is_bake_field", 4);
    let baked = VoxelBaker::new(&runner)
        .bake(&alpha_spec(), &reader(&files))
        .expect("bakes");
    let rgba = colour_rgba(0);
    let image = PixelImage::new(W, H, &rgba).unwrap();
    let field = HeightField::from_alpha(&image, [0, 0, W, H], 3).unwrap();
    let params = VoxelParams {
        voxel_size: 0.25,
        step: 0.5,
        bottom: true,
        merge_faces: true,
    };
    let direct = bake_field(field, &image, 16, 2, &params, |items, f| {
        items.iter().map(f).collect()
    })
    .unwrap();
    assert_eq!(baked.bytes, direct.encode().unwrap());
}

#[test]
fn an_unchanged_bake_is_a_cache_hit() {
    let files = files(0);
    let runner = runner("hit", 2);
    let baker = VoxelBaker::new(&runner);
    let first = baker.bake(&map_spec(), &reader(&files)).expect("bakes");
    let second = baker.bake(&map_spec(), &reader(&files)).expect("bakes");
    assert!(!first.cache_hit && second.cache_hit);
    assert_eq!(first.bytes, second.bytes);
    assert_eq!(first.key, second.key);
}

#[test]
fn a_changed_image_or_spec_misses() {
    let runner = runner("miss", 2);
    let baker = VoxelBaker::new(&runner);
    let (a, b) = (files(0), files(1));
    let first = baker.bake(&alpha_spec(), &reader(&a)).expect("bakes");
    let recoloured = baker.bake(&alpha_spec(), &reader(&b)).expect("bakes");
    assert!(!recoloured.cache_hit);
    assert_ne!(first.bytes, recoloured.bytes);
    let mut spec = alpha_spec();
    spec.lod_levels = 1;
    let relevelled = baker.bake(&spec, &reader(&a)).expect("bakes");
    assert!(!relevelled.cache_hit);
    assert_eq!(decode(&relevelled.bytes).lod_levels, 1);
    // The height image is an input only for `Map`, and a change to it misses.
    let mut c = files(0);
    let mut heights = height_rgba();
    heights[1] = 5;
    c.insert(HEIGHTS.into(), png(W, H, &heights));
    let m1 = baker.bake(&map_spec(), &reader(&a)).expect("bakes");
    let m2 = baker.bake(&map_spec(), &reader(&c)).expect("bakes");
    assert!(!m2.cache_hit);
    assert_ne!(m1.bytes, m2.bytes);
    assert!(
        baker
            .bake(&alpha_spec(), &reader(&c))
            .expect("bakes")
            .cache_hit
    );
}

#[test]
fn formatting_the_bake_file_does_not_miss() {
    let files = files(0);
    let runner = runner("format", 2);
    let baker = VoxelBaker::new(&runner);
    let terse = VoxelBakeSpec::from_ron(
        r#"(name: "field", image: "maps/field.png", heights: Alpha(height: 3), chunk_size: 16, voxel_size: 0.25, step: 0.5)"#,
    )
    .expect("reads");
    let spelled_out = VoxelBakeSpec::from_ron(
        r#"// Every default written out, in another order.
        (
            image: "maps/field.png",
            name: "field",
            lod_levels: 2,
            chunk_size: 16,
            merge_faces: true,
            bottom: true,
            step: 0.5,
            voxel_size: 0.25,
            region: None,
            heights: Alpha(height: 3),
        )"#,
    )
    .expect("reads");
    assert_eq!(terse, spelled_out);
    assert_eq!(terse, alpha_spec());
    let first = baker.bake(&terse, &reader(&files)).expect("bakes");
    assert!(
        baker
            .bake(&spelled_out, &reader(&files))
            .expect("bakes")
            .cache_hit
    );
    assert_eq!(VoxelBakeSpec::from_ron(&terse.to_ron()).unwrap(), terse);
    assert!(!first.cache_hit);
}

#[test]
fn alpha_and_map_heights() {
    let files = files(0);
    let runner = runner("heights", 2);
    let baker = VoxelBaker::new(&runner);
    let colour = colour_rgba(0);
    let alpha = decode(&baker.bake(&alpha_spec(), &reader(&files)).unwrap().bytes);
    let map = decode(&baker.bake(&map_spec(), &reader(&files)).unwrap().bytes);
    let heights = height_rgba();
    for y in 0..H {
        for x in 0..W {
            let i = ((y * W + x) * 4) as usize;
            let (xi, yi) = (i64::from(x), i64::from(y));
            assert_eq!(alpha.field.get(xi, yi), (colour[i + 3] >= 128).then_some(3));
            let g = heights[i + 1];
            assert_eq!(map.field.get(xi, yi), (g != 9).then_some(u16::from(g) * 2));
        }
    }
    // The field's texels are the colour image's, exactly.
    let rect = alpha.atlas.rects[0];
    assert_eq!(alpha.atlas.texels(rect), colour);
    assert_eq!(alpha.params.voxel_size, 0.25);
    assert_eq!(alpha.chunk_size, 16);
}

#[test]
fn a_region_cuts_the_images() {
    let files = files(0);
    let runner = runner("region", 2);
    let mut spec = map_spec();
    spec.region = Some([10, 5, 40, 24]);
    spec.chunk_size = 8;
    let baked = decode(
        &VoxelBaker::new(&runner)
            .bake(&spec, &reader(&files))
            .unwrap()
            .bytes,
    );
    assert_eq!([baked.field.width(), baked.field.height()], [40, 24]);
    let colour = colour_rgba(0);
    let heights = height_rgba();
    let texels = baked.atlas.texels(baked.atlas.rects[0]);
    for y in 0..24u32 {
        for x in 0..40u32 {
            let i = (((y + 5) * W + x + 10) * 4) as usize;
            let j = ((y * 40 + x) * 4) as usize;
            assert_eq!(texels[j..j + 4], colour[i..i + 4]);
            let g = heights[i + 1];
            assert_eq!(
                baked.field.get(i64::from(x), i64::from(y)),
                (g != 9).then_some(u16::from(g) * 2)
            );
        }
    }
}

#[test]
fn bad_bake_files_are_errors_not_panics() {
    let files = files(0);
    let runner = runner("bad", 2);
    let baker = VoxelBaker::new(&runner);
    let spec_err = |text: &str| {
        assert!(
            matches!(VoxelBakeSpec::from_ron(text), Err(VoxelBakeError::Spec(_))),
            "{text}"
        )
    };
    spec_err("not ron");
    spec_err(r#"(name: "a", image: "a.png", heights: Alpha(height: 1), colour: 3)"#);
    spec_err(r#"(name: "a/b", image: "a.png", heights: Alpha(height: 1))"#);
    spec_err(r#"(name: "", image: "a.png", heights: Alpha(height: 1))"#);
    spec_err(r#"(name: "a", image: "", heights: Alpha(height: 1))"#);
    spec_err(
        r#"(name: "a", image: "a.png", heights: Map(image: "h.png", channel: R, scale: 258))"#,
    );
    spec_err(
        r#"(name: "a", image: "a.png", heights: Alpha(height: 1), region: Some((0, 0, 0, 4)))"#,
    );

    let step_err =
        |spec: &VoxelBakeSpec, files: &std::collections::BTreeMap<String, Vec<u8>>| match baker
            .bake(spec, &reader(files))
        {
            Err(VoxelBakeError::Step(why)) => assert!(why.starts_with("field: "), "{why}"),
            other => panic!("{other:?}"),
        };
    let mut outside = alpha_spec();
    outside.region = Some([60, 0, 20, 10]);
    step_err(&outside, &files);
    let mut undivided = alpha_spec();
    undivided.chunk_size = 6;
    step_err(&undivided, &files);
    let mut flat = alpha_spec();
    flat.voxel_size = 0.0;
    step_err(&flat, &files);
    let mut not_png = files.clone();
    not_png.insert(COLOUR.into(), b"not an image".to_vec());
    step_err(&alpha_spec(), &not_png);
    let mut small = files.clone();
    small.insert(HEIGHTS.into(), png(4, 4, &[0; 64]));
    step_err(&map_spec(), &small);
    let mut missing = files.clone();
    missing.remove(HEIGHTS);
    assert!(matches!(
        baker.bake(&map_spec(), &reader(&missing)),
        Err(VoxelBakeError::Input(_))
    ));
}
