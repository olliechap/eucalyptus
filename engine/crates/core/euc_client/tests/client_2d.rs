//! The 2D game client on a headless GPU device, in both builds: with the default features, and
//! as a 2D game builds it, without the `world` feature (KERN-16), where the 3D pipelines are
//! refused at start.

use euc_client::{frame, start_game, Client, ClientDesc, EmptyCanvas, FEATURES_2D};

fn desc() -> ClientDesc {
    let mut desc = ClientDesc::new("Lift Shaft", "lift-shaft");
    desc.width = 640;
    desc.height = 360;
    desc
}

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("euc_client_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn two_d_client_without_world_opens_and_draws() {
    let dir = temp("canvas_2d");
    let path = dir.join("canvas.png");
    let client = Client::headless(desc().two_d()).unwrap();
    let names: Vec<&str> = client
        .renderer
        .features()
        .into_iter()
        .map(|(n, _)| n)
        .collect();
    assert_eq!(names.len(), FEATURES_2D.len(), "{names:?}");
    for name in FEATURES_2D {
        assert!(names.contains(&name), "{name} in {names:?}");
    }
    assert!(client.features.canvas().is_ok());
    let (mut client, mut scene) = start_game(client, |client| {
        EmptyCanvas::new(client).map(|s| s.with_shot(Some(path.clone())))
    })
    .unwrap();
    assert!(!frame(&mut client, &mut scene).unwrap());
    assert!(path.is_file());
    let (w, h, rgba) = client.capture().unwrap();
    assert_eq!((w, h), (640, 360));
    // 320x180 at exactly 2x: the light tile at the top left, the dark one beside it.
    let px = |x: u32, y: u32| {
        let i = ((y * w + x) * 4) as usize;
        [rgba[i], rgba[i + 1], rgba[i + 2]]
    };
    assert_eq!(px(0, 0), [96, 104, 92]);
    assert_eq!(px(32, 0), [80, 88, 78]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Without the `world` feature, a client asked for the 3D pipelines refuses at start and names
/// the feature, so the mistake does not show as a blank frame.
#[cfg(not(feature = "world"))]
#[test]
fn deferred_needs_the_world_feature() {
    for desc in [desc(), desc().two_d_with_world()] {
        let err = match Client::headless(desc) {
            Ok(_) => panic!("a 2D build opened a 3D client"),
            Err(err) => err,
        };
        assert_eq!(err, euc_client::NO_WORLD);
        assert!(err.contains("`world` feature"), "{err}");
    }
}
