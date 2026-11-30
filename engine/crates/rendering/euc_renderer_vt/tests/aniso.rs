//! Anisotropic sampling (REND-41): at anisotropy 1 it is REND-04's trilinear sampling bit for
//! bit; taps never read outside their own page's slot; a grazing footprint keeps detail that
//! trilinear blurs; and a footprint over missing pages falls back tap by tap.

mod common;

use common::{cook, reference_mips, unorm, ScriptedSource};
use euc_kernel::JobSystem;
use euc_renderer_vt::twin::{
    bilinear_with, decode, footprint, for_each_tap, lod_from_derivatives, sample_footprint,
    sample_grad, sample_lod, trilinear_levels, CpuAtlas,
};
use euc_renderer_vt::{
    cook_virtual_texture, pack_feedback, TableEntry, VirtualTextureId, VirtualTextureSystem,
    VtHeader, VtLayout, VtPageFormat, VtSettings,
};

type Mips = Vec<(u32, u32, Vec<u8>)>;

fn settings() -> VtSettings {
    VtSettings {
        atlas_size: 2048,
        ..VtSettings::default()
    }
}

/// A bilinear sample of a reference mip at `uv`, clamped at its edges.
fn reference(mips: &Mips, uv: [f32; 2], mip: u8) -> [f32; 4] {
    let (w, h, img) = &mips[usize::from(mip)];
    let (w, h) = (*w, *h);
    let uv = [uv[0].clamp(0.0, 1.0), uv[1].clamp(0.0, 1.0)];
    bilinear_with(uv[0] * w as f32, uv[1] * h as f32, |x, y| {
        let x = x.clamp(0, i64::from(w) - 1) as u32;
        let y = y.clamp(0, i64::from(h) - 1) as u32;
        decode(
            VtPageFormat::Rgba8Unorm,
            &img[((y * w + x) * 4) as usize..][..4],
        )
    })
}

fn mix(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn close(a: [f32; 4], b: [f32; 4], tolerance: f32) -> bool {
    a.iter().zip(&b).all(|(x, y)| (x - y).abs() <= tolerance)
}

/// A system with `cooked` added and the CPU atlas, every texel of which is a sentinel colour
/// until a page lands in it. `ask` says which mips feedback asks for, every page of each.
fn resident(cooked: &[u8], ask: &[u8]) -> (VirtualTextureSystem, VirtualTextureId, CpuAtlas) {
    let header = VtHeader::decode(cooked).unwrap();
    let mut system = VirtualTextureSystem::new(settings(), header.format);
    let id = system.add(&header).unwrap();
    let layout = system.layout(id).unwrap();
    let mut atlas = CpuAtlas::new(system.settings(), header.format);
    for t in atlas.texels.chunks_mut(4) {
        t.copy_from_slice(&[255, 0, 255, 255]);
    }
    let mut source = ScriptedSource::new(0).with(0, cooked.to_vec());
    for frame in 0..64u64 {
        source.frame = frame;
        let mut words = Vec::new();
        for &m in ask {
            let (pw, ph) = layout.pages(m);
            for y in 0..ph {
                for x in 0..pw {
                    words.extend(pack_feedback(id, m, x, y));
                }
            }
        }
        system.submit_feedback(frame, &words);
        let update = system.update(frame, &mut source).clone();
        atlas.apply(&update);
    }
    (system, id, atlas)
}

/// Sample points over the texture, page edges and texture edges included.
fn points() -> Vec<[f32; 2]> {
    let mut out = Vec::new();
    for j in 0..=16 {
        for i in 0..=16 {
            out.push([
                i as f32 / 16.0 + 0.0007 * j as f32,
                j as f32 / 16.0 + 0.0011,
            ]);
        }
    }
    out
}

/// Footprints in texels: round, grazing along u and v, diagonal, sheared, past the cap.
fn footprints() -> Vec<([f32; 2], [f32; 2])> {
    let t = 1.0 / 1024.0;
    vec![
        ([1.0 * t, 0.0], [0.0, 1.0 * t]),
        ([1.3 * t, 0.0], [0.0, 7.6 * t]),
        ([5.0 * t, 0.0], [0.0, 1.2 * t]),
        ([3.0 * t, 3.0 * t], [-0.5 * t, 0.5 * t]),
        ([8.0 * t, 0.0], [7.9 * t, 0.9 * t]),
        ([0.7 * t, 0.2 * t], [2.0 * t, 30.0 * t]),
        ([2.2 * t, 0.0], [0.0, 2.0 * t]),
    ]
}

#[test]
fn anisotropy_one_is_trilinear_exactly() {
    let cooked = cook(1024, 1024, &unorm());
    let (system, id, atlas) = resident(&cooked, &[0, 1, 2, 3]);
    let layout = system.layout(id).unwrap();
    for uv in points() {
        for (ddx, ddy) in footprints() {
            let lod = lod_from_derivatives(&layout, ddx, ddy, 0.0);
            let want = sample_lod(&system, &atlas, id, uv, lod);
            let got = sample_grad(&system, &atlas, id, uv, ddx, ddy, 1);
            assert_eq!(got, want, "{uv:?} {ddx:?} {ddy:?}");
        }
    }
}

#[test]
fn taps_never_read_past_a_page_border() {
    let cooked = cook(1024, 1024, &unorm());
    let mips = reference_mips(&cooked);
    let (system, id, atlas) = resident(&cooked, &[0, 1, 2, 3]);
    let layout = system.layout(id).unwrap();
    assert_eq!(system.stats().resident, 85, "every page is resident");
    let mut many_taps = 0;
    for uv in points() {
        for (ddx, ddy) in footprints() {
            for n in [2, 8, 16] {
                let f = footprint(&layout, ddx, ddy, 0.0, n);
                let got = sample_footprint(&system, &atlas, id, uv, &f);
                // The same taps on the reference mips, which have no slots and no borders.
                let (m0, m1, t) = trilinear_levels(&layout, f.lod);
                let mut want = [0.0; 4];
                for_each_tap(uv, &f, |tap| {
                    let s = mix(reference(&mips, tap, m0), reference(&mips, tap, m1), t);
                    for c in 0..4 {
                        want[c] += s[c] / f.taps as f32;
                    }
                });
                assert!(
                    close(got, want, 1e-3),
                    "{uv:?} {ddx:?} {ddy:?} anisotropy {n}: {got:?} vs {want:?}"
                );
                many_taps += usize::from(f.taps > 4);
            }
        }
    }
    assert!(
        many_taps > 0,
        "some footprints take more taps than the border is wide"
    );
}

/// Vertical stripes two texels wide: red changes across u, nothing changes along v.
fn stripes(side: u32) -> Vec<u8> {
    let mut out = Vec::new();
    for _ in 0..side {
        for x in 0..side {
            let on = (x / 2) % 2 == 0;
            out.extend([if on { 255 } else { 0 }, 128, 128, 255]);
        }
    }
    out
}

#[test]
fn a_grazing_sample_is_sharper_than_trilinear() {
    let side = 1024;
    let cooked =
        cook_virtual_texture(side, side, &stripes(side), &unorm(), &JobSystem::new(1)).unwrap();
    let (system, id, atlas) = resident(&cooked, &[0, 1, 2, 3]);
    // A road at a grazing angle: one texel across a pixel, eight along it.
    let t = 1.0 / side as f32;
    let (ddx, ddy) = ([t, 0.0], [0.0, 8.0 * t]);
    let contrast = |n: u32| {
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for i in 0..64 {
            // Texel centres across four stripes, in the middle of a page.
            let uv = [(300.5 + i as f32 * 0.25) * t, 0.3];
            let r = sample_grad(&system, &atlas, id, uv, ddx, ddy, n)[0];
            lo = lo.min(r);
            hi = hi.max(r);
        }
        hi - lo
    };
    let (trilinear, aniso) = (contrast(1), contrast(8));
    println!("stripe contrast: anisotropy 1 {trilinear:.3}, anisotropy 8 {aniso:.3}");
    assert!(aniso > 0.9, "anisotropy 8 keeps the stripes: {aniso}");
    assert!(
        trilinear < 0.05,
        "trilinear blurs them to grey: {trilinear}"
    );
}

#[test]
fn missing_pages_fall_back_per_tap() {
    let cooked = cook(1024, 1024, &unorm());
    let mips = reference_mips(&cooked);
    // Mips 2 and 3 everywhere, and mip 0 only in its left half: a footprint across the middle
    // spans resident and missing pages.
    let header = VtHeader::decode(&cooked).unwrap();
    let mut system = VirtualTextureSystem::new(settings(), header.format);
    let id = system.add(&header).unwrap();
    let layout: VtLayout = system.layout(id).unwrap();
    let mut atlas = CpuAtlas::new(system.settings(), header.format);
    let mut source = ScriptedSource::new(0).with(0, cooked.clone());
    for frame in 0..64u64 {
        source.frame = frame;
        let mut words = Vec::new();
        for (m, half) in [(3u8, false), (2, false), (0, true)] {
            let (pw, ph) = layout.pages(m);
            for y in 0..ph {
                for x in 0..pw {
                    if !half || x < pw / 2 {
                        words.extend(pack_feedback(id, m, x, y));
                    }
                }
            }
        }
        system.submit_feedback(frame, &words);
        let update = system.update(frame, &mut source).clone();
        atlas.apply(&update);
    }
    let table = system.table(id).unwrap();
    let resolved = |uv: [f32; 2], m: u8| {
        let (pw, ph) = layout.pages(m);
        let (mw, mh) = layout.mip_size(m);
        let uv = [uv[0].clamp(0.0, 1.0), uv[1].clamp(0.0, 1.0)];
        let px = ((uv[0] * mw as f32 / 128.0) as u32).min(pw - 1);
        let py = ((uv[1] * mh as f32 / 128.0) as u32).min(ph - 1);
        match table.entry(m, px, py) {
            Some(TableEntry { mip, .. }) => mip,
            None => panic!("mip 3 is resident, so every page has an ancestor"),
        }
    };
    let t = 1.0 / 1024.0;
    let mut mixed = 0;
    for j in 0..32 {
        let uv = [0.5 + (j as f32 - 16.0) * 0.6 * t, 0.1 + j as f32 * 0.025];
        let (ddx, ddy) = ([12.0 * t, 0.0], [0.0, 1.0 * t]);
        let f = footprint(&layout, ddx, ddy, 0.0, 16);
        assert_eq!(f.taps, 12);
        let got = sample_footprint(&system, &atlas, id, uv, &f);
        let (m0, m1, w) = trilinear_levels(&layout, f.lod);
        let mut want = [0.0; 4];
        let mut seen = Vec::new();
        for_each_tap(uv, &f, |tap| {
            let (r0, r1) = (resolved(tap, m0), resolved(tap, m1));
            seen.push(r0);
            let s = mix(reference(&mips, tap, r0), reference(&mips, tap, r1), w);
            for c in 0..4 {
                want[c] += s[c] / f.taps as f32;
            }
        });
        seen.sort();
        seen.dedup();
        mixed += usize::from(seen.len() > 1);
        assert!(close(got, want, 1e-3), "{uv:?}: {got:?} vs {want:?}");
        assert!(got.iter().all(|c| c.is_finite()), "never garbage: {got:?}");
    }
    assert!(
        mixed > 0,
        "some footprints span a resident and a missing page"
    );
}
