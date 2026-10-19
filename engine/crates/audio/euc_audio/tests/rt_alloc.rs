//! The audio thread's `process` must not allocate or free, whatever the game thread does.

use euc_audio::{
    AttenuationCurve, AudioConfig, AudioEngine, ContainerNode, EmitterPose, ParamId, ParamTarget,
    SoundBank, SoundEvent, SoundEventId, SpatialMode, VoicePriority, BANK_VERSION,
};
use euc_ecs::Entity;
use euc_math::{DVec3, WorldPos};
use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn main() {
    let config = AudioConfig {
        max_real_voices: 4,
        ..AudioConfig::default()
    };
    let (mut audio, mut renderer) = AudioEngine::with_renderer(config).unwrap();
    audio.load_media("tone", &[0.2; 2400], 1, 48_000).unwrap();
    audio.load_media("burst", &[0.3; 4800], 2, 48_000).unwrap();
    let mut wind = SoundEvent::simple("wind", "tone", "ambience");
    wind.root = ContainerNode::Sample {
        media: "tone".into(),
        volume_db: 0.0,
        pitch_semitones: 0.0,
        looping: true,
    };
    let mut call = SoundEvent::simple("call", "burst", "sfx");
    call.spatial = SpatialMode::ThreeD { spread_deg: 10.0 };
    call.attenuation = AttenuationCurve::default();
    call.doppler = 1.0;
    let mut landing = SoundEvent::simple("landing", "burst", "sfx");
    landing.priority = VoicePriority::Critical;
    let bank = SoundBank {
        version: BANK_VERSION,
        name: "rt".into(),
        events: vec![wind, call, landing],
    };
    audio.load_bank(&bank).unwrap();
    let height = ParamId::from_name("height");
    let ambience = audio.bus_named("ambience").unwrap();
    audio
        .bind_bus_param(
            ambience,
            height,
            ParamTarget::LowpassHz,
            &[[0.0, 500.0], [50.0, 20_000.0]],
        )
        .unwrap();
    audio.post(SoundEventId::from_name("wind"), None, &[]);
    let emitter = Entity::from_bits(1 << 32).unwrap();
    let mut out = vec![0.0f32; 256 * 2];
    let mut rt_allocs = 0;
    let mut rt_frees = 0;
    for i in 0..2000u32 {
        // Game thread: move things, post more voices than are real, play and free transient media.
        let x = f64::from(i % 100) - 50.0;
        audio.set_emitter(
            emitter,
            EmitterPose {
                velocity: euc_math::Vec3::new(5.0, 0.0, 0.0),
                ..EmitterPose::at(WorldPos(DVec3::new(x, 2.0, -10.0)))
            },
        );
        audio.set_global_param(height, (i % 60) as f32);
        if i % 2 == 0 {
            audio.post(SoundEventId::from_name("call"), Some(emitter), &[]);
        }
        if i % 25 == 0 {
            audio.post(SoundEventId::from_name("landing"), None, &[]);
        }
        if i % 7 == 0 {
            audio.play(&[0.1; 200], audio.master(), 0.5).unwrap();
        }
        audio.update();
        // Audio thread.
        let before = GLOBAL.report();
        renderer.process(&mut out);
        let after = GLOBAL.report();
        rt_allocs += after.allocations - before.allocations;
        rt_frees += after.frees - before.frees;
    }
    let stats = audio.stats();
    assert_eq!((rt_allocs, rt_frees), (0, 0), "process allocated or freed");
    assert!(
        stats.voices_stolen > 0,
        "the test should make voices compete"
    );
    println!(
        "rt_alloc: ok, {} callbacks, no allocations",
        stats.callbacks
    );
}
