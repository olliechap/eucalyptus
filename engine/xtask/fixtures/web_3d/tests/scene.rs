//! The fixture draws its scene natively too (VER-32): a settled offscreen frame shows each
//! object in its colour where the browser smoke's frame check reads it, so a check that fails
//! in a page points at the web path, not at the scene.

use euc_client::{frame, start_game, Client, ClientDesc};
use web_smoke_3d::{Fixture, COLOUR_TOLERANCE, KNOWN_BAD, NATIVE_COLOURS, SIZE};

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("web_smoke_3d_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn the_settled_frame_shows_each_object_where_the_check_reads_it() {
    let dir = temp("settled");
    let path = dir.join("settled.png");
    let mut desc = ClientDesc::new("Web smoke 3D", "web-smoke-3d");
    (desc.width, desc.height) = SIZE;
    desc.silent = true;
    let client = Client::headless(desc).unwrap();
    let (mut client, mut scene) = start_game(client, |client| {
        Ok(Fixture::new(client)?.with_shot(Some(path.clone())))
    })
    .unwrap();
    assert!(!frame(&mut client, &mut scene).unwrap());
    let (w, h, rgba) = client.capture().unwrap();
    assert_eq!((w, h), SIZE);
    let points = Fixture::check_points((w, h));
    let drawn: Vec<(&str, [u8; 3])> = points
        .iter()
        .map(|(name, [x, y])| {
            let i = ((y * w + x) * 4) as usize;
            (*name, [rgba[i], rgba[i + 1], rgba[i + 2]])
        })
        .collect();
    let off: Vec<String> = drawn
        .iter()
        .zip(NATIVE_COLOURS)
        .filter(|((_, got), (_, want))| {
            got.iter()
                .zip(want)
                .any(|(g, w)| g.abs_diff(*w) > COLOUR_TOLERANCE)
        })
        .map(|((name, got), (_, want))| format!("{name}: {got:?}, table {want:?}"))
        .collect();
    assert!(
        off.is_empty(),
        "the native frame moved from NATIVE_COLOURS: {off:?}; the whole frame: {drawn:?}"
    );
    // The table names the points in their order.
    let names: Vec<&str> = points.iter().map(|(n, _)| *n).collect();
    let table: Vec<&str> = NATIVE_COLOURS.iter().map(|(n, _)| *n).collect();
    assert_eq!(names, table);
    // The objects are their colours, so the table is not of a broken frame.
    let colour = |name: &str| {
        drawn
            .iter()
            .find(|(n, _)| *n == name)
            .unwrap()
            .1
            .map(i32::from)
    };
    let [r, g, b] = colour("red_box");
    assert!(r > g + 30 && r > b + 30, "red box {:?}", [r, g, b]);
    let [r, g, b] = colour("blue_sphere");
    assert!(b > r + 20 && b > g, "blue sphere {:?}", [r, g, b]);
    let [r, g, b] = colour("green_box");
    assert!(g > r && g > b, "green box {:?}", [r, g, b]);
    let [r, _, b] = colour("character");
    assert!(r > b && r > 40, "character {:?}", [r, b]);
    let highlight = colour("sphere_highlight");
    assert!(
        highlight.iter().all(|c| *c > 150),
        "highlight {highlight:?}"
    );
    println!("settled frame at {}", path.display());
}

#[test]
fn known_bad_points_are_check_points_with_a_fix() {
    let names: Vec<&str> = web_smoke_3d::CHECK_POINTS.iter().map(|(n, _)| *n).collect();
    for (point, fix) in KNOWN_BAD {
        assert!(names.contains(point), "{point}");
        assert!(!fix.is_empty());
    }
}
