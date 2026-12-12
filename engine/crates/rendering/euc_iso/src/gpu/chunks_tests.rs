//! Baked chunks on the GPU against a full GPU redraw and the CPU cache (ISO-07e).

use euc_math::{Vec2, Vec3};
use euc_rhi::Device;
use euc_tilemap::ExploreMask;

use crate::bake_tests::{dynamic, scenery, CHUNK, VIEW};
use crate::frame_tests::{person, GREY};
use crate::tests::STRICT;
use crate::{
    draw_explore_mask, ChunkCache, Draw, GpuChunkCache, IsoCamera, IsoFrame, IsoGpu, IsoProjection,
    Paint, Prim, Texel, GPU_BAKED_TEXEL_BYTES,
};

fn device() -> Option<Device> {
    Device::headless_for_test()
}

/// Pixels where the two disagree on what is drawn, and the largest depth gap where they agree.
fn differences(a: &[Texel], b: &[Texel]) -> (usize, f32) {
    let mut n = 0;
    let mut depth = 0.0f32;
    for (x, y) in a.iter().zip(b) {
        if x.is_empty() != y.is_empty() || x.color != y.color || x.paint != y.paint {
            n += 1;
        } else if !x.is_empty() {
            depth = depth.max((x.depth - y.depth).abs());
        }
    }
    (n, depth)
}

#[test]
fn a_baked_gpu_frame_equals_a_full_gpu_redraw_and_the_cpu() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(device) = device() else {
        return;
    };
    let gpu = IsoGpu::new(&device).expect("pipeline");
    let img = person();
    let iso = IsoProjection::dimetric_2to1(12.0);
    let mut cam = IsoCamera::new(iso, Vec2::new(VIEW[0] as f32, VIEW[1] as f32));
    let mut cache = GpuChunkCache::new(&gpu, iso, CHUNK, 2.0, usize::MAX).expect("cache");
    let mut cpu_cache = ChunkCache::new(iso, CHUNK, 2.0, usize::MAX);
    let mut frame = gpu.frame(VIEW[0], VIEW[1]).expect("targets");
    let mut full = gpu.frame(VIEW[0], VIEW[1]).expect("targets");
    for (i, center) in [(0.0, 0.0), (37.0, 11.0), (-50.0, 63.0)]
        .into_iter()
        .enumerate()
    {
        cam.look_at_px(Vec2::new(center.0, center.1));
        let proj = cam.view_projection();
        let report = cache
            .update(&gpu, &proj, VIEW, 1, |k, out| scenery(k, &img, out))
            .expect("bake");
        cpu_cache.update(&proj, VIEW, 1, |k, out| scenery(k, &img, out));
        if i == 0 {
            assert!(report.baked.len() > 4, "{report:?}");
        }
        assert_eq!(
            cache.keys().collect::<Vec<_>>(),
            cpu_cache.keys().collect::<Vec<_>>()
        );
        cache
            .compose(&gpu, &mut frame, &proj, &dynamic())
            .expect("compose");
        let baked = gpu.read_texels(&frame).expect("readback");

        let mut all = Vec::new();
        for key in cache.keys() {
            scenery(key, &img, &mut all);
        }
        all.extend(dynamic());
        gpu.draw(&mut full, &proj, &all).expect("draw");
        let redrawn = gpu.read_texels(&full).expect("readback");

        let mut cpu = IsoFrame::new(VIEW[0], VIEW[1]);
        cpu_cache.compose(&mut cpu, &proj);
        cpu.draw(&proj, &dynamic());

        let pixels = (VIEW[0] * VIEW[1]) as f64;
        let (n, depth) = differences(&baked, &redrawn);
        eprintln!("view {i}: baked vs redrawn on the GPU: {n} differ, depth {depth:e}");
        assert!(
            n as f64 <= 0.002 * pixels && depth <= 1e-3,
            "view {i}: {n} {depth}"
        );
        let (n, depth) = differences(&baked, cpu.texels());
        eprintln!("view {i}: GPU baked vs CPU baked: {n} differ, depth {depth:e}");
        assert!(
            n as f64 <= 0.002 * pixels && depth <= 1e-3,
            "view {i}: {n} {depth}"
        );
        assert!(baked.iter().filter(|t| !t.is_empty()).count() as f64 > pixels / 2.0);
    }
    gpu.destroy_frame(frame);
    gpu.destroy_frame(full);
    cache.clear(&gpu);
    assert_eq!(cache.bytes(), 0);
}

#[test]
fn gpu_chunks_evict_under_the_budget() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(device) = device() else {
        return;
    };
    let gpu = IsoGpu::new(&device).expect("pipeline");
    let img = person();
    let iso = IsoProjection::dimetric_2to1(12.0);
    let mut cam = IsoCamera::new(iso, Vec2::new(VIEW[0] as f32, VIEW[1] as f32));
    let mut probe = GpuChunkCache::new(&gpu, iso, CHUNK, 2.0, usize::MAX).expect("cache");
    probe
        .update(&gpu, &cam.view_projection(), VIEW, 0, |k, out| {
            scenery(k, &img, out)
        })
        .expect("bake");
    let budget = probe.bytes() * 3;
    assert_eq!(probe.bytes() % GPU_BAKED_TEXEL_BYTES, 0);
    probe.clear(&gpu);
    let mut cache = GpuChunkCache::new(&gpu, iso, CHUNK, 2.0, budget).expect("cache");
    let mut evicted = 0;
    for step in 0..30 {
        cam.look_at_px(Vec2::new(step as f32 * 40.0, 0.0));
        let proj = cam.view_projection();
        let near = cache.chunks_near(&proj, VIEW, 0);
        let report = cache
            .update(&gpu, &proj, VIEW, 0, |k, out| scenery(k, &img, out))
            .expect("bake");
        for k in &report.evicted {
            assert!(
                near.binary_search(k).is_err(),
                "evicted a chunk in view: {k:?}"
            );
        }
        evicted += report.evicted.len();
        assert!(
            report.bytes <= budget,
            "step {step}: {} > {budget}",
            report.bytes
        );
        assert_eq!(report.bytes, cache.bytes());
        for k in near {
            assert!(cache.is_baked(k));
        }
    }
    assert!(evicted > 10, "{evicted}");
    cache.clear(&gpu);
}

#[test]
fn the_gpu_mask_hides_unseen_ground_as_the_cpu_does() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(device) = device() else {
        return;
    };
    let gpu = IsoGpu::new(&device).expect("pipeline");
    let proj = IsoProjection {
        origin: Vec2::new(80.0, 48.0),
        ..IsoProjection::dimetric_2to1(12.0)
    };
    let ground = [Draw::new(
        Prim::Box {
            center: Vec3::new(0.0, 0.0, -0.25),
            half: Vec3::new(20.0, 20.0, 0.25),
            yaw: 0.0,
        },
        Paint::Flat(GREY),
    )];
    let mut mask = ExploreMask::new(0.5, 16).unwrap();
    mask.reveal_circle(Vec2::ZERO, 3.0, 1.0);
    const FOG: [u8; 4] = [10, 10, 30, 255];
    let mut cpu = IsoFrame::new(VIEW[0], VIEW[1]);
    cpu.draw(&proj, &ground);
    draw_explore_mask(&mut cpu, &proj, &mask, FOG);

    let mut cache = GpuChunkCache::new(&gpu, proj, CHUNK, 2.0, usize::MAX).expect("cache");
    let mut frame = gpu.frame(VIEW[0], VIEW[1]).expect("targets");
    cache
        .compose(&gpu, &mut frame, &proj, &ground)
        .expect("compose");
    cache
        .draw_explore_mask(&gpu, &mut frame, &proj, &mask, FOG)
        .expect("mask");
    let texels = gpu.read_texels(&frame).expect("readback");
    gpu.destroy_frame(frame);
    let fog = texels.iter().filter(|t| t.color == FOG).count();
    let shown = texels.iter().filter(|t| t.color == GREY).count();
    let (n, _) = differences(&texels, cpu.texels());
    eprintln!("mask: {fog} fog, {shown} shown, {n} differ from the CPU");
    assert!(fog > 1000 && shown > 100);
    // The dither's edge may round either way where a world point sits on a cell boundary.
    assert!(n as f64 <= 0.002 * (VIEW[0] * VIEW[1]) as f64, "{n}");
}

#[test]
fn the_gpu_cache_takes_reduced_motion_from_the_setting() {
    // ISO-28: the GPU cache forwards the setting to the layout its compose reads.
    use euc_reflect::settings::SettingValue;
    let Some(device) = device() else {
        return;
    };
    let gpu = IsoGpu::new(&device).expect("pipeline");
    let iso = IsoProjection::dimetric_2to1(12.0);
    let mut cache = GpuChunkCache::new(&gpu, iso, CHUNK, 2.0, usize::MAX).expect("cache");
    cache.set_flutter_step(5);
    assert!(cache.apply_setting(crate::REDUCED_MOTION, &SettingValue::Bool(true)));
    assert!(cache.reduced_motion());
    assert_eq!(cache.flutter_step(), 0);
    cache.set_flutter_time(2.0);
    assert_eq!(cache.flutter_step(), 0);
    cache.set_reduced_motion(false);
    cache.set_flutter_time(1.0);
    assert_eq!(cache.flutter_step(), 8);
}
