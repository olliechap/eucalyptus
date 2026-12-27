//! The 2D game client on a headless GPU device, in both builds: with the default features, and
//! as a 2D game builds it, without the `world` feature (KERN-16), where the 3D pipelines are
//! refused at start, and without `opus` (AUD-12), where Opus media is refused by name. KERN-17's
//! offscreen run, canvas restore and GPU frame gauge are checked here too, in both builds.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use euc_client::{frame, run, start_game, Client, ClientDesc, EmptyCanvas, Game, FEATURES_2D};
use euc_renderer::{CanvasFrame, CanvasLight, CanvasLighting, CanvasQuad};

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
    let client = Client::headless_for_test(desc().two_d()).unwrap();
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
        let err = match Client::headless_for_test(desc) {
            Ok(_) => panic!("a 2D build opened a 3D client"),
            Err(err) => err,
        };
        assert_eq!(err, euc_client::NO_WORLD);
        assert!(err.contains("`world` feature"), "{err}");
    }
}

/// Draws `left` frames of a plain canvas, counting them, then quits.
struct Frames {
    left: usize,
    drawn: Arc<AtomicUsize>,
}

impl Game for Frames {
    fn frame(&mut self, client: &mut Client) -> Result<bool, String> {
        client.begin_frame();
        client.features.canvas()?.submit(CanvasFrame::new(32, 18));
        client.render_2d(None)?;
        self.drawn.fetch_add(1, Ordering::SeqCst);
        self.left -= 1;
        Ok(self.left > 0)
    }
}

/// An offscreen run (as `--shot` asks for) builds no event loop and no window, so it works on a
/// machine with no display; on Linux, run it with `env -u DISPLAY -u WAYLAND_DISPLAY`.
#[test]
fn offscreen_run_draws_without_an_event_loop() {
    let drawn = Arc::new(AtomicUsize::new(0));
    // `run` makes its offscreen client with `Client::headless`, so record this test as running
    // here (VER-59), as `Client::headless_for_test` does for the other tests.
    euc_platform::running_test::enter_this_thread();
    let mut desc = desc().two_d();
    desc.offscreen = true;
    let count = drawn.clone();
    run(desc, move |_| {
        Ok(Frames {
            left: 3,
            drawn: count,
        })
    })
    .unwrap();
    assert_eq!(drawn.load(Ordering::SeqCst), 3);
}

/// KERN-61: a game made in steps starts once its maker is done, also in a screenshot run, and an
/// error in a step stops the run.
#[test]
fn a_game_made_in_steps_starts_when_it_is_whole() {
    use euc_client::{run_in_steps, MakeStep};
    euc_platform::running_test::enter_this_thread();
    let drawn = Arc::new(AtomicUsize::new(0));
    let mut desc = desc().two_d();
    desc.offscreen = true;
    let (count, mut steps) = (drawn.clone(), 0);
    run_in_steps(desc, move |_| {
        steps += 1;
        assert_eq!(count.load(Ordering::SeqCst), 0);
        Ok(match steps {
            1..5 => MakeStep::NotYet {
                fraction: steps as f32 / 5.0,
                line: "Growing the forest".into(),
            },
            _ => MakeStep::Done(Frames {
                left: 2,
                drawn: count.clone(),
            }),
        })
    })
    .unwrap();
    assert_eq!(drawn.load(Ordering::SeqCst), 2);

    let mut desc = self::desc().two_d();
    desc.offscreen = true;
    let failed = run_in_steps(desc, |_| {
        Err::<MakeStep<Frames>, _>("no room for a forest".to_string())
    });
    assert_eq!(failed.unwrap_err(), "no room for a forest");
}

/// A canvas handle the game cloned before a device loss still draws its textures after it: the
/// client builds the new canvas feature from the same handle and uploads its CPU copies again.
#[test]
fn canvas_handle_survives_recovery() {
    let mut client = Client::headless_for_test(desc().two_d()).unwrap();
    let canvas = client.features.canvas().unwrap().clone();
    let red = canvas
        .add_texture(2, 2, [255, 0, 0, 255].repeat(4))
        .unwrap();
    let mut frame = CanvasFrame::new(32, 18);
    frame.push(CanvasQuad::new(red, [0, 0, 2, 2], [0, 0]).sized([32, 18]));
    canvas.submit(frame);
    let red_at_origin = |client: &Client| {
        let (_, _, rgba) = client.capture().unwrap();
        rgba[..3].to_vec()
    };
    client.render_2d(None).unwrap();
    assert_eq!(red_at_origin(&client), [255, 0, 0]);

    client
        .renderer
        .device()
        .simulate_loss("driver reset (test)");
    // The frame finds the device lost and recovers; the next one draws on the new device.
    client.render_2d(None).unwrap();
    assert!(client.take_device_lost().is_some());
    client.render_2d(None).unwrap();
    assert_eq!(red_at_origin(&client), [255, 0, 0]);
    // The game's handle and texture id are still the client's.
    assert_eq!(canvas.texture_size(red), Some((2, 2)));
    assert_eq!(
        client.features.canvas().unwrap().texture_size(red),
        Some((2, 2))
    );
    assert!(client.renderer.device().take_validation_errors().is_empty());
}

/// REND-18: the canvas-sized target is a graph transient, so after a device loss the graph
/// builds it again and a rotated quad draws as it did before.
#[test]
fn canvas_survives_device_loss_with_its_target() {
    let mut client = Client::headless_for_test(desc().two_d()).unwrap();
    let canvas = client.features.canvas().unwrap().clone();
    let red = canvas
        .add_texture(2, 2, [255, 0, 0, 255].repeat(4))
        .unwrap();
    let mut frame = CanvasFrame::new(32, 18);
    frame.push(
        CanvasQuad::new(red, [0, 0, 2, 2], [8, 4])
            .sized([12, 6])
            .rotated(0.4),
    );
    canvas.submit(frame.clone());
    client.render_2d(None).unwrap();
    let before = client.capture().unwrap();
    assert!(client
        .renderer
        .graph_json()
        .unwrap()
        .contains(euc_renderer::Canvas2dFeature::TARGET));
    // The quad is drawn before the loss: red at its centre (canvas pixel 14, 7), the
    // background outside it, in whole canvas-pixel blocks.
    let (w, h, rgba) = &before;
    let at = |pixel: [f32; 2]| {
        let [x, y] = euc_renderer::canvas_to_window(&frame, *w, *h, pixel);
        let i = ((y as u32 * w + x as u32) * 4) as usize;
        rgba[i..i + 3].to_vec()
    };
    assert_eq!(at([14.5, 7.5]), [255, 0, 0]);
    assert_eq!(
        at([14.05, 7.05]),
        at([14.95, 7.95]),
        "one canvas pixel, one colour"
    );
    assert_eq!(
        at([1.5, 16.5]),
        [0, 0, 0],
        "the background outside the quad"
    );

    client
        .renderer
        .device()
        .simulate_loss("driver reset (test)");
    client.render_2d(None).unwrap();
    assert!(client.take_device_lost().is_some());
    canvas.submit(frame);
    client.render_2d(None).unwrap();
    assert_eq!(client.capture().unwrap(), before);
    assert!(client.renderer.device().take_validation_errors().is_empty());
}

/// REND-20: the light buffer is a graph transient too, so a lit frame with an emissive mask draws
/// the same after a device loss.
#[test]
fn lighting_survives_device_loss() {
    let mut client = Client::headless_for_test(desc().two_d()).unwrap();
    let canvas = client.features.canvas().unwrap().clone();
    let white = canvas.add_texture(1, 1, vec![255; 4]).unwrap();
    let mask = canvas.add_texture(1, 1, vec![255; 4]).unwrap();
    let mut frame = CanvasFrame::new(32, 18);
    frame.push(CanvasQuad::new(white, [0, 0, 1, 1], [0, 0]).sized([32, 18]));
    frame.push(
        CanvasQuad::new(white, [0, 0, 1, 1], [2, 2])
            .sized([4, 4])
            .with_emissive(mask),
    );
    frame.lighting = Some(CanvasLighting {
        ambient: [0.1; 3],
        lights: vec![CanvasLight::new([20.0, 9.0], 8.0, [0.8, 0.5, 0.2])],
    });
    canvas.submit(frame.clone());
    client.render_2d(None).unwrap();
    let before = client.capture().unwrap();
    assert!(client
        .renderer
        .graph_json()
        .unwrap()
        .contains(euc_renderer::Canvas2dFeature::LIGHT));
    // The lit frame is really lit before the loss, so the comparison after it is not two blanks.
    let (w, h, rgba) = &before;
    let scale = (w / 32).min(h / 18);
    let (ox, oy) = ((w - 32 * scale) / 2, (h - 18 * scale) / 2);
    let px = |x: u32, y: u32| {
        let i = (((oy + y * scale + scale / 2) * w + ox + x * scale + scale / 2) * 4) as usize;
        [rgba[i], rgba[i + 1], rgba[i + 2]]
    };
    let ambient = px(30, 1);
    assert!(
        ambient[0] == ambient[1] && ambient[1] == ambient[2],
        "{ambient:?}"
    );
    assert!(
        ambient[0] > 0 && ambient[0] < 128,
        "ambient only: {ambient:?}"
    );
    let lit = px(20, 9);
    assert!(
        lit[0] > lit[1] && lit[1] > lit[2],
        "the light's colour: {lit:?}"
    );
    assert!(lit[0] > ambient[0] && lit[0] < 255, "{lit:?}");
    assert_eq!(
        px(3, 3),
        [255; 3],
        "the emissive mask lights its pixels fully"
    );

    client
        .renderer
        .device()
        .simulate_loss("driver reset (test)");
    client.render_2d(None).unwrap();
    assert!(client.take_device_lost().is_some());
    canvas.submit(frame);
    client.render_2d(None).unwrap();
    assert_eq!(client.capture().unwrap(), before);
    assert!(client.renderer.device().take_validation_errors().is_empty());
}

/// Palettes and indexed textures come back after a device loss with the palette's latest
/// colours (REND-21).
#[test]
fn palettes_survive_device_loss() {
    let mut client = Client::headless_for_test(desc().two_d()).unwrap();
    let canvas = client.features.canvas().unwrap().clone();
    let palette = canvas
        .add_palette(&[[255, 0, 0, 255], [0, 0, 255, 255]])
        .unwrap();
    let indexed = canvas
        .add_indexed_texture(2, 1, vec![0, 1], palette)
        .unwrap();
    let mut frame = CanvasFrame::new(32, 18);
    frame.push(CanvasQuad::new(indexed, [0, 0, 2, 1], [0, 0]).sized([32, 18]));
    canvas.submit(frame.clone());
    client.render_2d(None).unwrap();
    // The update after the first upload is what must come back.
    let mut colours = vec![[255, 0, 0, 255], [0, 0, 255, 255]];
    euc_renderer::cycle_palette(&mut colours, 0..2, 1);
    canvas.update_palette(palette, &colours).unwrap();
    canvas.submit(frame.clone());
    client.render_2d(None).unwrap();
    let before = client.capture().unwrap();
    let (w, h, rgba) = &before;
    let px = |x: u32| {
        let i = (((h / 2) * w + x) * 4) as usize;
        [rgba[i], rgba[i + 1], rgba[i + 2]]
    };
    assert_eq!(
        px(w / 4),
        [0, 0, 255],
        "the left half reads the cycled entry 0"
    );
    assert_eq!(px(w * 3 / 4), [255, 0, 0], "the right half reads entry 1");

    client
        .renderer
        .device()
        .simulate_loss("driver reset (test)");
    client.render_2d(None).unwrap();
    assert!(client.take_device_lost().is_some());
    canvas.submit(frame);
    client.render_2d(None).unwrap();
    assert_eq!(client.capture().unwrap(), before);
    assert!(client.renderer.device().take_validation_errors().is_empty());
}

/// With pass timing on, the frame gauges carry the GPU time once timings come back; with it
/// off there is no GPU gauge, and the registry's snapshot says the row is not measured.
#[test]
fn gpu_frame_gauge_is_published() {
    const GPU: &str = "euc.frame.gpu_us";
    let measured = |client: &Client| {
        let rows = client
            .metric_registry()
            .snapshot(client.metrics(), "euc.frame.");
        rows.iter().find(|r| r.name == GPU).unwrap().measured
    };
    let mut client = Client::headless_for_test(desc().two_d()).unwrap();
    let canvas = client.features.canvas().unwrap().clone();
    canvas.submit(CanvasFrame::new(32, 18));
    client.begin_frame();
    assert!(!client.metrics().has_gauge(GPU));
    assert!(!measured(&client));
    client.renderer.set_pass_timing(true);
    client.render_2d(None).unwrap();
    // The timings come back without blocking a frame; a test waits for them.
    let timed = client.renderer.wait_pass_timings().is_some();
    client.begin_frame();
    if !client.renderer.timing_passes() {
        // An adapter without timestamps in encoders times nothing, so there is no GPU time.
        assert!(!timed);
        assert!(!client.metrics().has_gauge(GPU));
        return;
    }
    assert!(client.metrics().gauge(GPU) > 0, "no GPU time");
    assert!(measured(&client));
    client.renderer.set_pass_timing(false);
    client.render_2d(None).unwrap();
    client.begin_frame();
    assert!(!client.metrics().has_gauge(GPU));
    assert!(!measured(&client));
}

/// Mono Opus media of one packet whose payload is never decoded: valid to the container, so a
/// build without the decoder reads its header and refuses only the decode.
#[cfg(not(feature = "opus"))]
fn one_packet_opus_media() -> Vec<u8> {
    let pre_skip: u16 = 312;
    let frames = 960 - u64::from(pre_skip);
    let mut out = Vec::new();
    out.extend(euc_audio_codec::MAGIC);
    out.extend([euc_audio_codec::MediaCodec::Opus.id(), 1, 0, 0]);
    out.extend(euc_audio_codec::OPUS_RATE.to_le_bytes());
    out.extend(frames.to_le_bytes());
    out.extend(pre_skip.to_le_bytes());
    out.extend(960u16.to_le_bytes());
    out.extend(euc_audio_codec::SEEK_INTERVAL.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out.extend(1u32.to_le_bytes()); // packets
    out.extend(1u32.to_le_bytes()); // index entries
    out.extend(u64::MAX.to_le_bytes()); // no loop
    out.extend(0u64.to_le_bytes());
    out.extend(0u32.to_le_bytes()); // the index
    out.extend(1u16.to_le_bytes());
    out.push(0xf8);
    out
}

#[cfg(not(feature = "opus"))]
#[test]
fn no_opus_build_names_the_feature() {
    // A dev-dependency that turned Opus back on would make this test hollow, so it fails instead.
    const { assert!(!euc_audio::OPUS, "this build links the Opus decoder") };
    let media = one_packet_opus_media();
    let format = euc_audio_codec::media_format(&media).unwrap();
    assert_eq!(format.codec, euc_audio_codec::MediaCodec::Opus);
    let err = euc_audio_codec::decode_media(&media).unwrap_err();
    assert_eq!(err.0, euc_audio_codec::NO_OPUS);
    // The mixer refuses it the same way, and still plays PCM16 and IMA ADPCM.
    let mut audio = euc_client::Audio::headless(Default::default()).unwrap();
    let err = audio
        .engine
        .load_media_encoded("theme", media.clone(), 0)
        .unwrap_err();
    assert!(err.to_string().contains("`opus` feature"), "{err}");
    // Streamed media, as the client loads cooked Opus, is refused at load too, not played as
    // silence when a voice starts.
    let err = audio
        .engine
        .load_media_streamed("theme", media, 0)
        .unwrap_err();
    assert!(err.to_string().contains("`opus` feature"), "{err}");
    let tone: Vec<f32> = (0..4_800).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
    for codec in [
        euc_audio_codec::MediaCodec::Pcm16,
        euc_audio_codec::MediaCodec::ImaAdpcm,
    ] {
        let bytes = euc_audio_codec::encode_media(codec, &tone, 1, 48_000).unwrap();
        assert!(audio.engine.load_media_encoded("tone", bytes, 0).is_ok());
    }
}

/// REND-25: the cursor as a canvas pixel of the last submitted frame, with no frame built for
/// it, and `None` in the borders.
#[test]
fn cursor_reads_as_a_canvas_pixel() {
    use euc_platform::{now_ns, DeviceId, RawInputEvent, RawInputKind};
    let mut client = Client::headless_for_test(desc().two_d()).unwrap();
    let cursor_at = |client: &mut Client, x: f32, y: f32| {
        client.input.push(RawInputEvent {
            device: DeviceId::MOUSE,
            t_ns: now_ns(),
            kind: RawInputKind::MousePosition { x, y },
        });
        client.input.sample(false);
        client.cursor_canvas()
    };
    // No frame submitted yet.
    assert_eq!(cursor_at(&mut client, 100.0, 100.0), None);
    // 640x360 holds a 160x100 canvas at 3x (480x300), with 80- and 30-pixel borders.
    client
        .features
        .canvas()
        .unwrap()
        .submit(CanvasFrame::new(160, 100));
    assert_eq!(cursor_at(&mut client, 83.0, 36.0), Some([1.0, 2.0]));
    assert_eq!(cursor_at(&mut client, 50.0, 100.0), None, "left border");
    assert_eq!(cursor_at(&mut client, 300.0, 340.0), None, "bottom border");
}

/// REND-27: a streaming texture draws what was written, a rectangle write changes only its
/// texels, and after a device loss it is transparent until the next write.
#[test]
fn streaming_texture_survives_device_loss_as_transparent() {
    let mut client = Client::headless_for_test(desc().two_d()).unwrap();
    let canvas = client.features.canvas().unwrap().clone();
    let (tw, th) = (8u32, 4u32);
    let tex = canvas.create_streaming_texture(tw, th).unwrap();
    let mut frame = CanvasFrame::new(32, 16);
    frame.clear = [0.0, 1.0, 0.0, 1.0];
    frame.push(CanvasQuad::new(tex, [0, 0, tw, th], [0, 0]).sized([32, 16]));
    let red = [255, 0, 0, 255].repeat((tw * th) as usize);
    let draw = |client: &mut Client, canvas: &euc_renderer::Canvas2d| {
        canvas.submit(frame.clone());
        client.render_2d(None).unwrap();
        client.capture().unwrap()
    };
    // The colour at the middle of texel (tx, ty).
    let texel = |shot: &(u32, u32, Vec<u8>), tx: u32, ty: u32| {
        let (w, h, rgba) = shot;
        let [x, y] = euc_renderer::canvas_to_window(
            &frame,
            *w,
            *h,
            [tx as f32 * 4.0 + 2.0, ty as f32 * 4.0 + 2.0],
        );
        let i = ((y as u32 * w + x as u32) * 4) as usize;
        [rgba[i], rgba[i + 1], rgba[i + 2]]
    };
    // Before any write it is transparent: the green background shows.
    let shot = draw(&mut client, &canvas);
    assert_eq!(texel(&shot, 3, 1), [0, 255, 0]);
    canvas.write_texture(tex, &red).unwrap();
    let shot = draw(&mut client, &canvas);
    assert_eq!(texel(&shot, 3, 1), [255, 0, 0]);
    // A 2x2 blue write at (5, 1) changes those four texels and no others.
    canvas
        .write_rect(tex, [5, 1, 2, 2], &[0, 0, 255, 255].repeat(4))
        .unwrap();
    let shot = draw(&mut client, &canvas);
    for ty in 0..th {
        for tx in 0..tw {
            let inside = (5..7).contains(&tx) && (1..3).contains(&ty);
            let want = if inside { [0, 0, 255] } else { [255, 0, 0] };
            assert_eq!(texel(&shot, tx, ty), want, "texel ({tx}, {ty})");
        }
    }

    client
        .renderer
        .device()
        .simulate_loss("driver reset (test)");
    client.render_2d(None).unwrap();
    assert!(client.take_device_lost().is_some());
    // No copy is kept: transparent until the game writes again.
    let shot = draw(&mut client, &canvas);
    assert_eq!(texel(&shot, 3, 1), [0, 255, 0]);
    assert_eq!(texel(&shot, 5, 1), [0, 255, 0]);
    canvas.write_texture(tex, &red).unwrap();
    let shot = draw(&mut client, &canvas);
    assert_eq!(texel(&shot, 5, 1), [255, 0, 0]);
    assert!(client.renderer.device().take_validation_errors().is_empty());
}

/// A key made for one test from the seed `byte`, never a real one.
struct TestKey(ed25519_dalek::SigningKey);

impl TestKey {
    fn new(byte: u8) -> Self {
        Self(ed25519_dalek::SigningKey::from_bytes(&[byte; 32]))
    }
}

impl euc_io::PackageSigner for TestKey {
    fn public_key(&self) -> [u8; 32] {
        self.0.verifying_key().to_bytes()
    }

    fn sign(&self, message: &[u8]) -> [u8; 64] {
        ed25519_dalek::Signer::sign(&self.0, message).to_bytes()
    }
}

/// IO-37: a client that carries a content key starts only on a package signed with it. A package
/// without a signature, one signed with another key and a content folder each stop it from
/// starting, with no fallback to the content folder or to no content.
#[test]
fn a_client_with_a_key_refuses_unsigned_content() {
    use euc_client::{ContentKey, ContentSource};
    use euc_io::PackageSigner;
    use euc_package::{KeyKind, PublicKey};

    let dir = temp("content_key");
    let (key, other) = (TestKey::new(1), TestKey::new(2));
    let package = |name: &str, signer: Option<&TestKey>| {
        let mut writer = euc_io::PackageWriter::new(7, 0);
        writer.set_block_leaves(true);
        writer
            .add(euc_io::PackageAsset {
                id: euc_asset_db::AssetId::from_path("a.bin"),
                type_name: euc_asset_db::types::FILE.into(),
                path: Some("a.bin".into()),
                locality: 0,
                levels: vec![vec![7; 5000]],
            })
            .unwrap();
        let path = dir.join(name);
        std::fs::write(&path, writer.finish().unwrap()).unwrap();
        if let Some(signer) = signer {
            euc_io::sign_package(&path, signer).unwrap();
        }
        ContentSource::Package(path)
    };
    let public = PublicKey::from_bytes(KeyKind::Dev, key.public_key()).unwrap();
    let build_key = ContentKey::from_build(Some(euc_package::content_key_value(&public).leak()));
    let open = |source: ContentSource| {
        let mut desc = desc().two_d();
        desc.content = Some(source);
        desc.content_key = build_key;
        Client::headless_for_test(desc)
    };

    let client = open(package("signed.mpak", Some(&key))).unwrap();
    assert_eq!(client.content.read("a.bin").unwrap(), vec![7u8; 5000]);
    drop(client);

    let folder = dir.join("content");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("a.bin"), b"loose").unwrap();
    for (source, says) in [
        (package("unsigned.mpak", None), "is not signed"),
        (package("other.mpak", Some(&other)), "content key"),
        (ContentSource::Folder(folder), "content key"),
    ] {
        let at = source.to_string();
        let err = match open(source) {
            Ok(_) => panic!("{at} started the game"),
            Err(err) => err,
        };
        assert!(err.contains(&at) && err.contains(says), "{at}: {err}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `ui.narration` through the client's own path (UI-31): a settings commit reaches the voice, and
/// `update_ui` speaks the tree the game shows.
#[test]
fn narration_follows_the_settings_and_the_ui() {
    use std::cell::RefCell;
    use std::rc::Rc;

    use euc_platform::speech::{Speech, SpeechBackend, SpeechParams, Utterance};
    use euc_reflect::settings::SettingValue;
    use euc_ui::{ReactiveCx, ScreenLayer, TextSource, UiRootDesc, UiTree};

    struct Recorder(Rc<RefCell<Vec<String>>>);
    impl SpeechBackend for Recorder {
        fn speak(&mut self, utterance: &Utterance) {
            self.0.borrow_mut().push(utterance.text.clone());
        }
        fn stop(&mut self) {}
        fn set_params(&mut self, params: SpeechParams) {
            self.0
                .borrow_mut()
                .push(format!("rate {}", params.rate_percent));
        }
    }

    let said = Rc::new(RefCell::new(Vec::new()));
    let mut client = Client::headless_for_test(desc().two_d()).unwrap();
    client.set_speech(Speech::with_backend(Box::new(Recorder(Rc::clone(&said)))));
    let mut ui = UiTree::new(UiRootDesc::default());
    let mut cx = ReactiveCx::new();
    let (_, screen) = ui.push_screen(ScreenLayer::Modal);
    ui.set_a11y_label(screen, Some(TextSource::Raw("Paused".into())));
    client.update_ui(&mut ui, &mut cx, 0.016);
    assert!(said.borrow().is_empty(), "off by default");
    let store = &mut client.settings.store;
    store
        .set("ui.narration_rate", SettingValue::Int(200))
        .unwrap();
    store.set("ui.narration", SettingValue::Bool(true)).unwrap();
    client.apply_settings();
    client.update_ui(&mut ui, &mut cx, 0.016);
    assert_eq!(*said.borrow(), ["rate 200", "Paused"]);
}
