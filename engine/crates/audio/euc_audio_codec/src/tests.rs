use std::sync::Arc;

use super::*;

fn tonal(frames: usize, channels: usize, rate: u32) -> Vec<f32> {
    let mut out = Vec::with_capacity(frames * channels);
    for i in 0..frames {
        let t = i as f64 / f64::from(rate);
        for ch in 0..channels {
            let lift = ch as f64 * 0.37;
            let s = 0.30 * (std::f64::consts::TAU * 220.0 * t + lift).sin()
                + 0.20 * (std::f64::consts::TAU * 1250.0 * t).sin()
                + 0.10 * (std::f64::consts::TAU * 3700.0 * t + 2.0 * lift).sin();
            out.push(s as f32);
        }
    }
    out
}

/// Seeded pink noise (Paul Kellet's filter over xorshift white noise).
fn pink(frames: usize, channels: usize, seed: u64) -> Vec<f32> {
    let mut state = seed | 1;
    let mut rows = [[0.0f64; 7]; 2];
    let mut out = Vec::with_capacity(frames * channels);
    for _ in 0..frames {
        for row in rows.iter_mut().take(channels) {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let white = (state >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0;
            let b = row;
            b[0] = 0.99886 * b[0] + white * 0.0555179;
            b[1] = 0.99332 * b[1] + white * 0.0750759;
            b[2] = 0.96900 * b[2] + white * 0.1538520;
            b[3] = 0.86650 * b[3] + white * 0.3104856;
            b[4] = 0.55000 * b[4] + white * 0.5329522;
            b[5] = -0.7616 * b[5] - white * 0.0168980;
            let s = b[0] + b[1] + b[2] + b[3] + b[4] + b[5] + b[6] + white * 0.5362;
            b[6] = white * 0.115926;
            out.push((s * 0.08) as f32);
        }
    }
    out
}

fn music(kbps: u16) -> OpusEncodeSettings {
    OpusEncodeSettings {
        kbps,
        signal: OpusSignal::Music,
        lsb_depth: 24,
    }
}

fn decode_all(media: &[u8]) -> Vec<f32> {
    let mut stream = OpusStream::open(Arc::from(media)).expect("opens");
    let info = stream.info();
    let mut out = vec![0.0; info.frames as usize * info.channels];
    let mut at = 0;
    while at < out.len() {
        let n = stream.decode(&mut out[at..]).expect("decodes");
        assert!(n > 0, "ended early");
        at += n * info.channels;
    }
    assert_eq!(stream.decode(&mut [0.0; 64]).unwrap(), 0);
    out
}

fn decode_from(media: &[u8], frame: u64, frames: usize) -> Vec<f32> {
    let mut stream = OpusStream::open(Arc::from(media)).expect("opens");
    let channels = stream.info().channels;
    stream.seek(frame).expect("seeks");
    let mut out = vec![0.0; frames * channels];
    let mut at = 0;
    while at < out.len() {
        let n = stream.decode(&mut out[at..]).expect("decodes");
        assert!(n > 0, "ended early");
        at += n * channels;
    }
    out
}

fn snr_db(reference: &[f32], test: &[f32]) -> f64 {
    let (mut signal, mut noise) = (0.0f64, 0.0f64);
    for (r, t) in reference.iter().zip(test) {
        signal += f64::from(*r).powi(2);
        noise += f64::from(r - t).powi(2);
    }
    10.0 * (signal / noise.max(1e-30)).log10()
}

#[test]
#[cfg_attr(miri, ignore)]
fn libopus_version_is_pinned() {
    assert_eq!(libopus_version(), LIBOPUS_VERSION);
    assert!(FINGERPRINT.starts_with(LIBOPUS_VERSION));
}

#[test]
#[cfg_attr(miri, ignore)]
fn encoded_audio_snr_above_threshold() {
    let source = tonal(48_000 * 10, 2, OPUS_RATE);
    let mut measured = Vec::new();
    for (kbps, floor) in [(128, 28.0), (64, 22.0)] {
        let media = encode_opus(&source, 2, None, music(kbps)).unwrap();
        let snr = snr_db(&source, &decode_all(&media));
        measured.push((kbps, snr));
        assert!(snr >= floor, "{kbps} kbps: {snr:.1} dB, under {floor} dB");
    }
    // Measured 34.3 and 29.8 dB.
    println!("tonal stereo SNR: {measured:?}");
}

/// In-place radix-2 FFT; returns the power per bin.
fn power_spectrum(signal: &[f64]) -> Vec<f64> {
    let n = signal.len();
    assert!(n.is_power_of_two());
    let mut re = signal.to_vec();
    let mut im = vec![0.0; n];
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let angle = -std::f64::consts::TAU / len as f64;
        for start in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (s, c) = (angle * k as f64).sin_cos();
                let (a, b) = (start + k, start + k + len / 2);
                let tr = re[b] * c - im[b] * s;
                let ti = re[b] * s + im[b] * c;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        len <<= 1;
    }
    re.iter().zip(&im).map(|(r, i)| r * r + i * i).collect()
}

/// Energy in the octave bands 125 Hz to 16 kHz of one channel, over 8192-sample windows.
fn octave_bands(samples: &[f32], channels: usize, ch: usize) -> Vec<f64> {
    const N: usize = 8192;
    let centres = [125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];
    let mono: Vec<f64> = samples
        .iter()
        .skip(ch)
        .step_by(channels)
        .map(|s| f64::from(*s))
        .collect();
    let mut bands = vec![0.0; centres.len()];
    for window in mono.as_chunks::<N>().0 {
        let power = power_spectrum(window);
        for (band, centre) in bands.iter_mut().zip(centres) {
            let lo = (centre / std::f64::consts::SQRT_2 / 48_000.0 * N as f64) as usize;
            let hi =
                ((centre * std::f64::consts::SQRT_2 / 48_000.0 * N as f64) as usize).min(N / 2);
            *band += power[lo..hi].iter().sum::<f64>();
        }
    }
    bands
}

#[test]
#[cfg_attr(miri, ignore)]
fn opus_noise_band_energy() {
    // Waveform SNR means nothing on noise; the band energies must hold instead.
    // Measured 1.18 dB (scalar libopus 1.6.1, 96 kbps).
    const BOUND_DB: f64 = 2.0;
    let source = pink(48_000 * 4, 2, 0x5eed);
    let decoded = decode_all(&encode_opus(&source, 2, None, music(96)).unwrap());
    let mut worst = 0.0f64;
    for ch in 0..2 {
        for (s, d) in octave_bands(&source, 2, ch)
            .iter()
            .zip(octave_bands(&decoded, 2, ch))
        {
            worst = worst.max((10.0 * (d / s).log10()).abs());
        }
    }
    println!("worst octave band difference: {worst:.2} dB");
    assert!(worst <= BOUND_DB, "{worst:.2} dB over {BOUND_DB} dB");
}

/// The lag in -range..=range at which `test` best matches `reference`.
fn best_lag(reference: &[f32], test: &[f32], range: i64) -> i64 {
    let mut best = (f64::MIN, 0);
    for lag in -range..=range {
        let mut sum = 0.0;
        for (i, r) in reference.iter().enumerate() {
            if let Some(t) = test.get((i as i64 + lag).max(0) as usize) {
                sum += f64::from(*r) * f64::from(*t);
            }
        }
        if sum > best.0 {
            best = (sum, lag);
        }
    }
    best.1
}

#[test]
#[cfg_attr(miri, ignore)]
fn opus_length_and_alignment_exact() {
    for frames in [1, 959, 960, 961, 48_000 * 3 + 17] {
        let source = tonal(frames, 1, OPUS_RATE);
        let media = encode_opus(&source, 1, None, music(96)).unwrap();
        let info = OpusInfo::parse(&media).unwrap();
        assert_eq!(info.pre_skip, 312);
        assert_eq!(info.frames, frames as u64);
        assert_eq!(
            u64::from(info.packet_count),
            (frames as u64 + 312).div_ceil(FRAME_SAMPLES as u64)
        );
        let decoded = decode_all(&media);
        assert_eq!(decoded.len(), frames);
        if frames > 48_000 {
            let middle = 24_000..28_000;
            assert_eq!(
                best_lag(&source[middle.clone()], &decoded[middle.start..], 32),
                0
            );
        }
    }
}

#[test]
#[cfg_attr(miri, ignore)]
fn opus_seek_is_sample_accurate() {
    let frames = 48_000 * 6;
    for (name, source) in [
        ("tonal", tonal(frames, 2, OPUS_RATE)),
        ("noise", pink(frames, 2, 7)),
    ] {
        let media = encode_opus(&source, 2, None, music(128)).unwrap();
        let linear = decode_all(&media);
        let mut seed = 0x1234_5678u64;
        for _ in 0..5 {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let target = (seed >> 33) as usize % (frames - 4800);
            let seeked = decode_from(&media, target as u64, 4800);
            let snr = snr_db(&linear[target * 2..(target + 4800) * 2], &seeked);
            assert!(snr >= 60.0, "{name} seek to {target}: {snr:.1} dB");
        }
    }
}

/// A looped music fixture: a short intro, then a body of whole periods of every tone.
fn looped_music() -> (Vec<f32>, u64) {
    let loop_start = 65_760u64;
    // 220, 1250 and 3700 Hz all repeat every 4800 frames (0.1 s) at 48 kHz.
    let frames = loop_start as usize + 4800 * 30;
    (tonal(frames, 2, OPUS_RATE), loop_start)
}

#[test]
#[cfg_attr(miri, ignore)]
fn opus_loop_entry_is_bit_exact() {
    let (source, loop_start) = looped_music();
    let media = encode_opus(&source, 2, Some(loop_start), music(128)).unwrap();
    let info = OpusInfo::parse(&media).unwrap();
    assert!(info.loop_entry_prepared);
    assert_eq!(info.loop_start, Some(loop_start));
    let linear = decode_all(&media);
    let entry = decode_from(&media, loop_start, 4800);
    let at = loop_start as usize * 2;
    assert!(
        linear[at..at + 9600]
            .iter()
            .zip(&entry)
            .all(|(a, b)| a.to_bits() == b.to_bits()),
        "the loop entry does not decode bit for bit as linear playback"
    );
}

#[test]
#[cfg_attr(miri, ignore)]
fn opus_loop_seam_is_clean() {
    let (source, loop_start) = looped_music();
    let frames = source.len() / 2;
    let media = encode_opus(&source, 2, Some(loop_start), music(128)).unwrap();
    let linear = decode_all(&media);
    let error_bound = linear
        .iter()
        .zip(&source)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    // The seam as the player hears it: the last 50 ms, then the loop entry.
    let mut seam = linear[(frames - 2400) * 2..].to_vec();
    seam.extend(decode_from(&media, loop_start, 2400));
    let step = |s: &[f32], ch: usize| {
        s.as_chunks::<2>()
            .0
            .iter()
            .zip(s.as_chunks::<2>().0.iter().skip(1))
            .map(|(a, b)| (a[ch] - b[ch]).abs())
            .fold(0.0f32, f32::max)
    };
    let mut source_seam = source[(frames - 2400) * 2..].to_vec();
    source_seam
        .extend_from_slice(&source[loop_start as usize * 2..(loop_start as usize + 2400) * 2]);
    for ch in 0..2 {
        assert!(step(&seam, ch) <= step(&source_seam, ch) + 2.0 * error_bound);
    }
    let rms =
        |w: &[f32]| (w.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>() / w.len() as f64).sqrt();
    let window = 240 * 2;
    let across = rms(&seam[2400 * 2 - window / 2..2400 * 2 + window / 2]);
    for neighbour in [
        rms(&seam[2400 * 2 - 3 * window / 2..2400 * 2 - window / 2]),
        rms(&seam[2400 * 2 + window / 2..2400 * 2 + 3 * window / 2]),
    ] {
        assert!((20.0 * (across / neighbour).log10()).abs() <= 1.0);
    }
}

#[test]
#[cfg_attr(miri, ignore)]
fn opus_44100_source_resampled() {
    let n = 44_100 * 3;
    let source = tonal(n, 2, 44_100);
    let (resampled, loop_start) = resample_to_48k(&source, 2, 44_100, Some(44_100)).unwrap();
    let out_frames = resampled.len() / 2;
    assert_eq!(out_frames as u64, (n as u64 * 160 + 73) / 147);
    assert_eq!(loop_start, Some(48_000));
    let ideal = tonal(out_frames, 2, OPUS_RATE);
    // The body wraps, so compare inside it, away from the start.
    let middle = 4800 * 2..(out_frames - 4800) * 2;
    let resample_snr = snr_db(&ideal[middle.clone()], &resampled[middle.clone()]);
    assert!(resample_snr > 60.0, "resampler alone: {resample_snr:.1} dB");
    let via_resample = decode_all(&encode_opus(&resampled, 2, None, music(128)).unwrap());
    let direct = decode_all(&encode_opus(&ideal, 2, None, music(128)).unwrap());
    let a = snr_db(&ideal[middle.clone()], &via_resample[middle.clone()]);
    let b = snr_db(&ideal[middle.clone()], &direct[middle]);
    assert!(
        (a - b).abs() <= 1.0,
        "resampled {a:.1} dB, direct {b:.1} dB"
    );
}

#[test]
fn sin_pi_is_exact_in_reduction_and_close_to_libm() {
    use crate::encode::{cos_pi, sin_pi};
    // Within the first octant the reference is libm on a well-conditioned argument.
    for den in [7, 1000, 20_480, 131_072, 2_457_600] {
        for step in 0..=200 {
            let num = den * step / 800;
            let x = std::f64::consts::PI * num as f64 / den as f64;
            for (ours, reference) in [(sin_pi(num, den), x.sin()), (cos_pi(num, den), x.cos())] {
                let ulps = (ours.to_bits() as i64 - reference.to_bits() as i64).abs();
                assert!(ulps <= 2, "{num}/{den}: {ours} against {reference}");
            }
        }
    }
    // The folds are exact: whole turns, half turns and reflections give the same bits.
    for (num, den) in [(1, 3), (5, 7), (123_456, 131_072), (-77, 1000)] {
        let s = sin_pi(num, den);
        assert_eq!(sin_pi(num + 2 * den, den).to_bits(), s.to_bits());
        assert_eq!(sin_pi(num + den, den).to_bits(), (-s).to_bits());
        assert_eq!(sin_pi(den - num, den).to_bits(), s.to_bits());
    }
    assert_eq!(sin_pi(0, 5), 0.0);
    assert_eq!(sin_pi(1, 2), 1.0);
    assert_eq!(cos_pi(0, 5), 1.0);
}

fn table_bytes(rate: u32) -> Vec<u8> {
    let kernel = crate::encode::kernel_table(rate);
    let table = &kernel.0;
    table
        .iter()
        .flat_map(|w| w.to_bits().to_le_bytes())
        .collect()
}

#[test]
fn resample_kernel_table_golden() {
    // The same bits on every OS and architecture: the kernel uses no platform maths.
    let up = blake3::hash(&table_bytes(44_100)).to_hex().to_string();
    let down = blake3::hash(&table_bytes(96_000)).to_hex().to_string();
    assert_eq!(
        (up.as_str(), down.as_str()),
        (GOLDEN_TABLE_UP, GOLDEN_TABLE_DOWN)
    );
}

const GOLDEN_TABLE_UP: &str = "aa863463c487db8a941a5a825b47b6ac5245b0617131536bc805af2f3e1ce3ee";
const GOLDEN_TABLE_DOWN: &str = "7d2d25ba007c1499c6d62832b6e481bd5c12fc42d9f54c4029df906643bd2e9e";

/// The filter's response at `f` cycles per lower-rate sample, from the whole phase table read
/// as one filter at `SINC_PHASES` times the input rate.
fn table_response(rate: u32, freqs: &[f64]) -> Vec<f64> {
    let kernel = crate::encode::kernel_table(rate);
    let (table, taps) = (&kernel.0, kernel.1);
    let phases = 1024usize;
    let centre = taps as i64 / 2 - 1;
    let scale = if rate <= OPUS_RATE {
        1.0
    } else {
        f64::from(OPUS_RATE) / f64::from(rate)
    };
    let mut taps_at = Vec::with_capacity(taps * phases);
    for j in 0..taps {
        for k in 0..phases {
            let i = (j as i64 - centre) * phases as i64 - k as i64;
            taps_at.push((i, table[k * taps + j]));
        }
    }
    freqs
        .iter()
        .map(|f| {
            let w = std::f64::consts::TAU * f * scale / phases as f64;
            let sum: f64 = taps_at.iter().map(|(i, g)| g * (w * *i as f64).cos()).sum();
            sum / phases as f64
        })
        .collect()
}

#[test]
#[cfg_attr(miri, ignore)]
fn resample_response() {
    for rate in [44_100, 96_000] {
        let pass: Vec<f64> = (0..=24).map(|i| 0.459 * f64::from(i) / 24.0).collect();
        for (f, h) in pass.iter().zip(table_response(rate, &pass)) {
            let db = 20.0 * h.abs().log10();
            assert!(db.abs() <= 0.001, "{rate}: {db} dB at {f}");
        }
        let stop: Vec<f64> = (0..=60)
            .map(|i| 0.4906 + 1.5 * f64::from(i) / 60.0)
            .collect();
        for (f, h) in stop.iter().zip(table_response(rate, &stop)) {
            let db = 20.0 * h.abs().max(1e-300).log10();
            assert!(db <= -105.0, "{rate}: {db} dB at {f}");
        }
    }
}

fn tone_mix(frames: usize, rate: u32, tones: &[f64]) -> Vec<f32> {
    let gain = 0.9 / tones.len() as f64;
    (0..frames)
        .map(|i| {
            let t = i as f64 / f64::from(rate);
            let s: f64 = tones
                .iter()
                .enumerate()
                .map(|(n, hz)| (std::f64::consts::TAU * hz * t + n as f64).sin())
                .sum();
            (s * gain) as f32
        })
        .collect()
}

#[test]
#[cfg_attr(miri, ignore)]
fn resample_tone_mix_against_ideal() {
    let cases: [(u32, &[f64], f64); 3] = [
        (44_100, &[997.0, 3000.0, 7000.0, 12_000.0, 19_000.0], 115.0),
        (22_050, &[997.0, 3000.0, 6000.0, 9500.0], 115.0),
        (
            96_000,
            &[997.0, 5000.0, 12_000.0, 19_000.0, 21_900.0],
            125.0,
        ),
    ];
    for (rate, tones, floor) in cases {
        let source = tone_mix(rate as usize, rate, tones);
        let (out, _) = resample_to_48k(&source, 1, rate, None).unwrap();
        assert_eq!(out.len(), 48_000);
        let ideal = tone_mix(48_000, OPUS_RATE, tones);
        let snr = snr_db(&ideal[2000..46_000], &out[2000..46_000]);
        println!("{rate} Hz tone mix: {snr:.1} dB");
        assert!(snr >= floor, "{rate}: {snr:.1} dB under {floor}");
    }
}

#[test]
#[cfg_attr(miri, ignore)]
fn resample_loop_body_is_periodic() {
    // 5000 frames at 44.1 kHz is 5442.18 at 48 kHz, so two bodies round to twice one.
    let (intro, body) = (1000, 5000);
    let source = pink(intro + body, 2, 3);
    let mut twice = source.clone();
    twice.extend_from_slice(&source[intro * 2..]);
    let (one, start) = resample_to_48k(&source, 2, 44_100, Some(intro as u64)).unwrap();
    let (two, start_two) = resample_to_48k(&twice, 2, 44_100, Some(intro as u64)).unwrap();
    let start = start.unwrap() as usize;
    assert_eq!(Some(start as u64), start_two);
    let body_out = one.len() / 2 - start;
    assert_eq!(body_out, 5442);
    assert_eq!(two.len() / 2 - start, 2 * body_out);
    let repeated: Vec<f32> = [&one[start * 2..], &one[start * 2..]].concat();
    assert!(repeated
        .iter()
        .zip(&two[start * 2..])
        .all(|(a, b)| a.to_bits() == b.to_bits()));
    assert_eq!(&one[..start * 2], &two[..start * 2]);

    // A body of whole periods: the seam's step is no larger than the steps around it.
    let tone: Vec<f32> = (0..44_100 + 4410)
        .map(|i| (std::f64::consts::TAU * 441.0 * f64::from(i) / 44_100.0).sin() as f32 * 0.5)
        .collect();
    let (out, start) = resample_to_48k(&tone, 1, 44_100, Some(4410)).unwrap();
    let start = start.unwrap() as usize;
    let mut seam = out[out.len() - 200..].to_vec();
    seam.extend_from_slice(&out[start..start + 200]);
    let steps: Vec<f32> = seam.windows(2).map(|w| (w[1] - w[0]).abs()).collect();
    let around = steps
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != 199)
        .map(|(_, s)| *s);
    assert!(steps[199] <= around.fold(0.0, f32::max) * 1.0001);
}

#[test]
fn resample_48k_is_passthrough() {
    let source = pink(5000, 2, 9);
    let (out, start) = resample_to_48k(&source, 2, OPUS_RATE, Some(17)).unwrap();
    assert_eq!(out, source);
    assert_eq!(start, Some(17));
    assert!(resample_to_48k(&source, 2, 7_999, None).is_err());
    assert!(resample_to_48k(&source, 2, 192_001, None).is_err());
}

/// Run by the tests below in a child process with glibc's FMA paths masked; prints nothing
/// unless asked.
#[test]
#[cfg_attr(miri, ignore)]
fn host_hashes_for_a_child() {
    if std::env::var_os("EUC_AUDIO_CODEC_CHILD").is_none() {
        return;
    }
    let (source, loop_start) = looped_music();
    let bytes = encode_opus(&source, 2, Some(loop_start), music(128)).unwrap();
    println!("OPUS={}", blake3::hash(&bytes).to_hex());
    println!(
        "MATH={}",
        blake3::Hash::from(host_math_fingerprint()).to_hex()
    );
}

/// The child's (opus, math) hashes with glibc's AVX2 and FMA maths masked.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn masked_host_hashes() -> (String, String) {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "tests::host_hashes_for_a_child",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("EUC_AUDIO_CODEC_CHILD", "1")
        .env("GLIBC_TUNABLES", "glibc.cpu.hwcaps=-AVX2,-FMA,-FMA4,-AVX")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    let field = |key: &str| {
        text.lines()
            .find_map(|l| {
                l.split_once(key)
                    .map(|(_, v)| v.split_whitespace().next().unwrap_or(""))
            })
            .unwrap_or_else(|| panic!("no {key} from the child: {text}"))
            .to_string()
    };
    (field("OPUS="), field("MATH="))
}

#[test]
#[cfg_attr(miri, ignore)]
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn opus_bytes_ignore_glibc_fma_path() {
    // Evidence, not a guarantee: the host math fingerprint keeps such hosts apart anyway.
    let (source, loop_start) = looped_music();
    let bytes = encode_opus(&source, 2, Some(loop_start), music(128)).unwrap();
    assert_eq!(
        blake3::hash(&bytes).to_hex().as_str(),
        masked_host_hashes().0
    );
}

#[test]
#[cfg_attr(miri, ignore)]
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn host_math_fingerprint_detects_fma_path() {
    let here = blake3::Hash::from(host_math_fingerprint())
        .to_hex()
        .to_string();
    assert_eq!(
        here,
        blake3::Hash::from(host_math_fingerprint())
            .to_hex()
            .as_str()
    );
    // Masking changes glibc's maths only where it had FMA paths to choose.
    if std::arch::is_x86_feature_detected!("fma") && std::arch::is_x86_feature_detected!("avx2") {
        assert_ne!(here, masked_host_hashes().1);
    }
}

#[test]
#[cfg_attr(miri, ignore)]
fn opus_encode_is_reproducible() {
    let (source, loop_start) = looped_music();
    let once = encode_opus(&source, 2, Some(loop_start), music(128)).unwrap();
    assert_eq!(
        once,
        encode_opus(&source, 2, Some(loop_start), music(128)).unwrap()
    );
    let parallel: Vec<Vec<u8>> = std::thread::scope(|scope| {
        let jobs: Vec<_> = (0..4)
            .map(|_| scope.spawn(|| encode_opus(&source, 2, Some(loop_start), music(128)).unwrap()))
            .collect();
        jobs.into_iter().map(|j| j.join().unwrap()).collect()
    });
    assert!(parallel.iter().all(|p| *p == once));
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    assert_eq!(blake3::hash(&once).to_hex().as_str(), GOLDEN_LOOPED_MUSIC);
}

/// blake3 of the looped music fixture at 128 kbps, on the canonical cook host's triple.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
const GOLDEN_LOOPED_MUSIC: &str =
    "9effd82dfe4092f4b79a97e22428c1a97ee86be3def23a793146a5c78aeca05f";

#[test]
#[cfg_attr(miri, ignore)]
fn hostile_opus_media_refused() {
    let source = tonal(48_000 * 3, 2, OPUS_RATE);
    let good = encode_opus(&source, 2, Some(1000), music(64)).unwrap();
    let info = OpusInfo::parse(&good).unwrap();
    let ext = HEADER_BYTES;
    let index_at = ext + OPUS_EXTENSION_BYTES;
    let data_at = index_at + info.index_count as usize * 4;
    let set = |at: usize, bytes: &[u8]| {
        let mut m = good.clone();
        m[at..at + bytes.len()].copy_from_slice(bytes);
        m
    };
    let mut cases: Vec<(&str, Vec<u8>)> = vec![
        (
            "frames too large",
            set(12, &(info.frames + 960).to_le_bytes()),
        ),
        ("frames near overflow", set(12, &u64::MAX.to_le_bytes())),
        (
            "index count",
            set(ext + 12, &(info.index_count + 1).to_le_bytes()),
        ),
        ("index not from 0", set(index_at, &1u32.to_le_bytes())),
        (
            "index not increasing",
            set(index_at + 4, &0u32.to_le_bytes()),
        ),
        (
            "index out of range",
            set(index_at + 4, &u32::MAX.to_le_bytes()),
        ),
        ("empty packet", set(data_at, &0u16.to_le_bytes())),
        ("long packet", set(data_at, &1277u16.to_le_bytes())),
        ("truncated", good[..good.len() - 1].to_vec()),
        ("trailing", [good.as_slice(), &[0]].concat()),
        ("frame size", set(ext + 2, &480u16.to_le_bytes())),
        ("sample rate", set(8, &44_100u32.to_le_bytes())),
        ("flags", set(ext + 6, &3u16.to_le_bytes())),
        ("reserved", set(ext + 24, &[1])),
        ("loop past end", set(ext + 16, &info.frames.to_le_bytes())),
        ("channels", set(5, &[3])),
        ("header only", good[..HEADER_BYTES].to_vec()),
    ];
    for (name, media) in cases.drain(..) {
        assert!(OpusInfo::parse(&media).is_err(), "{name} was accepted");
        assert!(
            media_format(&media).is_err(),
            "{name} was accepted by media_format"
        );
        assert!(
            OpusStream::open(Arc::from(media.as_slice())).is_err(),
            "{name} opened"
        );
    }
    // Packets that pass the container but not the decoder: a 10 ms TOC, and mono in stereo.
    let toc_10ms = set(data_at + 2, &[good[data_at + 2] & 0b0000_0111 | (17 << 3)]);
    let mono_toc = set(data_at + 2, &[good[data_at + 2] & !0b100]);
    for (name, media) in [("10 ms TOC", toc_10ms), ("mono TOC", mono_toc)] {
        let mut stream = OpusStream::open(Arc::from(media.as_slice())).expect("container is fine");
        assert!(stream.decode(&mut [0.0; 9600]).is_err(), "{name} decoded");
    }
}

/// AUD-01's test signal: two tones and a slow sweep, at most half scale.
fn aud01_signal(frames: usize, channels: usize) -> Vec<f32> {
    (0..frames)
        .flat_map(|f| {
            let t = f as f32 / 48_000.0;
            (0..channels).map(move |c| {
                let sweep = (std::f32::consts::TAU * (110.0 + 400.0 * t) * t).sin();
                let tone = (std::f32::consts::TAU * (440.0 + 220.0 * c as f32) * t).sin();
                0.3 * tone + 0.2 * sweep
            })
        })
        .collect()
}

#[test]
fn eam_pcm16_and_adpcm_bytes_unchanged() {
    // blake3 of encode_media's bytes: AUD-01's encoders, with PCM16's full scale at 32768 since
    // APIPE-34 (item 11), which changed both goldens once.
    let pcm = aud01_signal(3000 + 123, 2);
    for (codec, golden) in [
        (MediaCodec::Pcm16, GOLDEN_PCM16),
        (MediaCodec::ImaAdpcm, GOLDEN_ADPCM),
    ] {
        let bytes = encode_media(codec, &pcm, 2, 44_100).unwrap();
        assert_eq!(blake3::hash(&bytes).to_hex().as_str(), golden, "{codec:?}");
        let (back, format) = decode_media(&bytes).unwrap();
        assert_eq!((format.frames, back.len()), (3123, pcm.len()));
    }
}

const GOLDEN_PCM16: &str = "eb5f2df56d128b1a74d7050f24b7a419858114993e5f164253f5af260774402a";
const GOLDEN_ADPCM: &str = "51b891d73815aef45584434c1a6fab8bc15db7e911d08b0af9907aa50164e227";

#[test]
fn eam_pcm16_and_adpcm_round_trip() {
    let source = tonal(4000, 2, 22_050);
    for codec in [MediaCodec::Pcm16, MediaCodec::ImaAdpcm] {
        let media = encode_media(codec, &source, 2, 22_050).unwrap();
        let format = media_format(&media).unwrap();
        assert_eq!(
            (format.codec, format.channels, format.frames),
            (codec, 2, 4000)
        );
    }
}

/// Mono Opus media of `packets` one-byte packets (a CELT 20 ms TOC with no frame data, which
/// decodes as concealment): about 3 bytes a packet for 960 frames each.
fn one_byte_packets(packets: u32) -> Vec<u8> {
    let pre_skip = 312u16;
    let frames = u64::from(packets) * FRAME_SAMPLES as u64 - u64::from(pre_skip);
    let index_count = packets.div_ceil(u32::from(SEEK_INTERVAL));
    let mut m = header(MediaCodec::Opus, 1, OPUS_RATE, frames);
    m.extend(pre_skip.to_le_bytes());
    m.extend((FRAME_SAMPLES as u16).to_le_bytes());
    m.extend(SEEK_INTERVAL.to_le_bytes());
    m.extend(0u16.to_le_bytes());
    m.extend(packets.to_le_bytes());
    m.extend(index_count.to_le_bytes());
    m.extend(u64::MAX.to_le_bytes());
    m.extend(0u64.to_le_bytes());
    for k in 0..index_count {
        m.extend((k * u32::from(SEEK_INTERVAL) * 3).to_le_bytes());
    }
    for _ in 0..packets {
        m.extend(1u16.to_le_bytes());
        m.push(31 << 3);
    }
    m
}

#[test]
#[cfg_attr(miri, ignore)]
fn a_whole_decode_of_tiny_opus_packets_is_bounded() {
    // Past the cap: the header reads, but a whole decode is refused before anything is sized
    // by the declared length (about 180 KB that once asked for 230 MB and more).
    let packets = (MAX_WHOLE_DECODE_SAMPLES / FRAME_SAMPLES) as u32 + 2;
    let long = one_byte_packets(packets);
    let format = media_format(&long).unwrap();
    assert!(format.frames as usize > MAX_WHOLE_DECODE_SAMPLES);
    let err = decode_media(&long).unwrap_err();
    assert!(
        err.to_string().contains("too long to decode at once"),
        "{err}"
    );
    // Within the cap it decodes, and the output is the declared length, grown as it decoded.
    let short = one_byte_packets(120);
    let (pcm, format) = decode_media(&short).unwrap();
    assert_eq!(pcm.len(), format.frames as usize);
    assert!(pcm.capacity() <= 2 * pcm.len(), "{}", pcm.capacity());
}

#[test]
fn a_streamed_header_with_an_absurd_rate_is_refused() {
    let pcm = vec![0.0; 64];
    let mut media = encode_media(MediaCodec::Pcm16, &pcm, 1, 48_000).unwrap();
    assert!(media_format(&media).is_ok());
    for rate in [1u32, 7_999, 192_001, u32::MAX] {
        media[8..12].copy_from_slice(&rate.to_le_bytes());
        let err = media_format(&media).unwrap_err();
        assert!(err.to_string().contains("8 to 192 kHz"), "{rate}: {err}");
        assert!(encode_media(MediaCodec::ImaAdpcm, &pcm, 1, rate).is_err());
    }
    for rate in [MIN_SOURCE_RATE, MAX_SOURCE_RATE] {
        media[8..12].copy_from_slice(&rate.to_le_bytes());
        assert!(media_format(&media).is_ok(), "{rate}");
    }
}

/// APIPE-34, item 4: a rate's resampling kernel is built once and shared.
#[test]
#[cfg_attr(miri, ignore)]
fn a_rates_kernel_is_built_once() {
    let a = crate::encode::kernel_table(44_100);
    let b = crate::encode::kernel_table(44_100);
    assert!(Arc::ptr_eq(&a, &b));
    assert!(!Arc::ptr_eq(&a, &crate::encode::kernel_table(32_000)));
}

/// APIPE-34, item 7: every encode refuses NaN and infinity, naming the frame and channel.
#[test]
#[cfg_attr(miri, ignore)]
fn non_finite_samples_are_refused() {
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut pcm = aud01_signal(4_800, 2);
        pcm[2 * 7 + 1] = bad;
        let expected = format!("sample 7 of channel 1 is {bad}");
        for codec in [MediaCodec::Pcm16, MediaCodec::ImaAdpcm] {
            let err = encode_media(codec, &pcm, 2, 48_000).unwrap_err();
            assert!(err.0.contains(&expected), "{codec:?}: {err}");
        }
        let err = encode_opus(&pcm, 2, None, music(96)).unwrap_err();
        assert!(err.0.contains(&expected), "Opus: {err}");
    }
    assert_eq!(first_non_finite(&[0.0, 1.0, -1.0], 1), None);
}

/// APIPE-34, item 9: a short buffer is an error, not a panic and not the end of the media.
#[test]
#[cfg_attr(miri, ignore)]
fn short_buffers_are_refused() {
    let pcm = aud01_signal(3_000, 2);
    let adpcm = encode_media(MediaCodec::ImaAdpcm, &pcm, 2, 48_000).unwrap();
    let mut short = [0.0f32; 10];
    assert!(decode_adpcm_block(media_data(&adpcm), 2, 3_000, 0, &mut short).is_err());
    let mut whole = vec![0.0f32; ADPCM_BLOCK_FRAMES * 2];
    assert_eq!(
        decode_adpcm_block(media_data(&adpcm), 2, 3_000, 0, &mut whole).unwrap(),
        ADPCM_BLOCK_FRAMES.min(3_000)
    );
    let media = encode_opus(&pcm, 2, None, music(96)).unwrap();
    let mut stream = OpusStream::open(Arc::from(media.as_slice())).unwrap();
    assert!(stream.decode(&mut [0.0; 1]).is_err());
    assert!(stream.decode(&mut [0.0; 2]).unwrap() > 0);
}

/// APIPE-34, item 11: PCM16 round-trips every 16-bit value exactly, at a WAV's scale.
#[test]
fn pcm16_is_exact_at_a_wavs_scale() {
    let values: Vec<f32> = (i16::MIN..=i16::MAX)
        .step_by(7)
        .chain([i16::MAX])
        .map(|v| f32::from(v) / 32768.0)
        .collect();
    let media = encode_media(MediaCodec::Pcm16, &values, 1, 48_000).unwrap();
    assert_eq!(decode_media(&media).unwrap().0, values);
    // +1.0 is past the largest 16-bit value and clamps to it.
    let media = encode_media(MediaCodec::Pcm16, &[1.0], 1, 48_000).unwrap();
    assert_eq!(decode_media(&media).unwrap().0, [32767.0 / 32768.0]);
}

/// Reads `frames` from a stream over [`HeldOpus`] in chunks of `chunk` frames, letting `release`
/// packets out before each read, as a browser's event loop lets WebCodecs' outputs out between
/// frames. Returns the samples and how many reads came back short of what was asked.
fn read_held(
    stream: &mut AsyncOpus<HeldOpus>,
    frames: usize,
    chunk: usize,
    release: u64,
) -> (Vec<f32>, usize) {
    let channels = stream.info().channels;
    let mut out = vec![0.0; frames * channels];
    let mut at = 0;
    let mut short = 0;
    while at < out.len() {
        stream.decoder_mut().release(release);
        let end = (at + chunk * channels).min(out.len());
        let n = stream.decode(&mut out[at..end]).expect("decodes");
        if n * channels < end - at {
            assert!(stream.waiting(), "ended early");
            short += 1;
            assert!(short < 100_000, "never answered");
        }
        at += n * channels;
    }
    (out, short)
}

fn held(media: &[u8]) -> AsyncOpus<HeldOpus> {
    let info = OpusInfo::parse(media).unwrap();
    AsyncOpus::with_decoder(Arc::from(media), HeldOpus::new(info.channels).unwrap()).unwrap()
}

/// AUD-20: a decoder that answers later gives the frames libopus gives when asked, bit for bit,
/// however its answers and the reads are paced, and says it is waiting, not ended, until they
/// come.
#[test]
#[cfg_attr(miri, ignore)]
fn a_later_answering_decoder_gives_libopus_frames_bit_for_bit() {
    for channels in [1, 2] {
        let source = tonal(48_000 * 3 + 123, channels, OPUS_RATE);
        let media = encode_opus(&source, channels, None, music(96)).unwrap();
        let linear = decode_all(&media);
        let frames = linear.len() / channels;
        for (chunk, release) in [(1024, 1), (37, 2), (4800, 0), (960, 3)] {
            let mut stream = held(&media);
            if release == 0 {
                // Nothing has answered: no frames, still waiting.
                assert_eq!(stream.decode(&mut [0.0; 64]).unwrap(), 0);
                assert!(stream.waiting());
            }
            let (out, short) = read_held(&mut stream, frames, chunk, release.max(1));
            assert!(
                out.iter()
                    .zip(&linear)
                    .all(|(a, b)| a.to_bits() == b.to_bits()),
                "{channels} channels, reads of {chunk}, {release} a read"
            );
            assert_eq!(stream.decode(&mut [0.0; 64]).unwrap(), 0);
            assert!(!stream.waiting(), "the end reads as the end");
            if release == 1 && chunk > FRAME_SAMPLES {
                assert!(short > 0, "a slow decoder leaves reads short");
            }
        }
    }
}

/// AUD-20: seeks, and a prepared loop entry, land on the same samples as libopus's stream.
#[test]
#[cfg_attr(miri, ignore)]
fn a_later_answering_decoder_seeks_as_libopus_does() {
    let (source, loop_start) = looped_music();
    let media = encode_opus(&source, 2, Some(loop_start), music(128)).unwrap();
    for target in [0, 1, 959, 960, 20_000, loop_start, loop_start + 4321] {
        let reference = decode_from(&media, target, 4800);
        let mut stream = held(&media);
        // Read a little first, so the seek drops frames in flight.
        read_held(&mut stream, 3000, 512, 2);
        stream.seek(target).unwrap();
        let (out, _) = read_held(&mut stream, 4800, 700, 1);
        assert!(
            out.iter()
                .zip(&reference)
                .all(|(a, b)| a.to_bits() == b.to_bits()),
            "seek to {target}"
        );
    }
}

/// AUD-20: the decoder is kept a lead ahead of what has been read, and no further.
#[test]
#[cfg_attr(miri, ignore)]
fn a_later_answering_decoder_runs_its_lead_ahead() {
    let source = tonal(48_000 * 4, 2, OPUS_RATE);
    let media = encode_opus(&source, 2, None, music(96)).unwrap();
    let mut stream = held(&media);
    // The default lead, a second, is submitted at open.
    assert_eq!(
        stream.in_flight(),
        DEFAULT_LEAD_FRAMES.div_ceil(FRAME_SAMPLES) as u64
    );
    let lead = 72_000;
    stream.set_lead(lead).unwrap();
    let packets = lead.div_ceil(FRAME_SAMPLES) as u64;
    assert_eq!(stream.in_flight(), packets);
    for _ in 0..60 {
        stream.decoder_mut().release(3);
        let mut out = vec![0.0; 1500 * 2];
        stream.decode(&mut out).unwrap();
        // What is in flight covers the lead past what was read, and one packet more at most.
        let ahead = stream.in_flight() as usize * FRAME_SAMPLES;
        assert!(
            ahead >= lead && stream.in_flight() <= packets + 1,
            "{ahead}"
        );
    }
    assert!(stream.decoder_mut().submitted > packets);
}

/// AUD-20: the table of contents read without libopus gives what libopus gives.
#[test]
fn packet_shapes_match_libopus() {
    for toc in 0..=255u8 {
        for second in [0u8, 1, 2, 3, 0x3f, 0x85] {
            let packet = [toc, second, 0, 0];
            let libopus = opus::packet::get_nb_samples(&packet, OPUS_RATE).ok();
            let stereo = matches!(
                opus::packet::get_nb_channels(&packet),
                Ok(opus::Channels::Stereo)
            );
            let ours = packet_shape(&packet);
            if let Some(samples) = libopus {
                assert_eq!(
                    ours,
                    Some((samples, stereo)),
                    "toc {toc:#04x} {second:#04x}"
                );
            }
        }
    }
    assert_eq!(packet_shape(&[]), None);
}

/// AUD-20: the browser test's fixture (`tests/fixtures/webcodecs.eam`, a quarter second of
/// stereo tones at 96 kbps) and the samples it holds as libopus's decode of it, which the browser
/// test compares WebCodecs' decode with. Made by encoding `tonal(12_000, 2, 48_000)` with
/// `music(96)` and writing `decode_all`'s samples as little-endian `f32`.
#[test]
#[cfg_attr(miri, ignore)]
fn the_webcodecs_fixture_holds_libopus_decode() {
    let media = include_bytes!("../tests/fixtures/webcodecs.eam");
    let reference: Vec<f32> = include_bytes!("../tests/fixtures/webcodecs-libopus.f32")
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    let pcm = decode_all(media);
    assert!(
        pcm.len() == reference.len()
            && pcm
                .iter()
                .zip(&reference)
                .all(|(a, b)| a.to_bits() == b.to_bits())
    );
}
