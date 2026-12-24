//! The helpers the included area files use, on the Vulkan backend.

#![allow(dead_code)]

use std::time::Duration;

use euc_rhi::{
    gpu_required, Buffer, BufferDesc, BufferUsage, DeviceDesc, Format, InstanceDesc, QueueKind,
    RhiError, StagingBacking, StagingDesc, Texture, TextureDesc, TextureUsage, ValidationKind,
    REQUIRE_GPU_VAR,
};
use euc_rhi_vulkan::{CommandEncoder, Device, Instance};

pub use crate::shaders::*;

/// How long a test waits for the GPU before it calls it a failure.
pub const WAIT: Duration = Duration::from_secs(60);

/// Rounds of poll and wait for idle a readback gets to land, as `euc_rhi`'s suite bounds its own.
pub const READBACK_ROUNDS: usize = 8;

/// Polls `try_take` until it gives a value, waiting for idle between tries, at most
/// [`READBACK_ROUNDS`] times; panics naming `what` and the bound if it never does.
pub fn until_landed<T>(device: &Device, what: &str, mut try_take: impl FnMut() -> Option<T>) -> T {
    for _ in 0..READBACK_ROUNDS {
        device.poll();
        if let Some(value) = try_take() {
            return value;
        }
        device.wait_idle().unwrap();
    }
    device.poll();
    if let Some(value) = try_take() {
        return value;
    }
    panic!("{what} did not land after {READBACK_ROUNDS} waits for idle")
}

/// A device on the best Vulkan adapter, with the validation layer on when it is installed, or
/// `None` when the machine has none (the test then passes), unless `EUC_REQUIRE_GPU=1`.
pub fn device() -> Option<Device> {
    device_with(&DeviceDesc::for_test())
}

pub fn device_with(desc: &DeviceDesc) -> Option<Device> {
    static NAMED: std::sync::Once = std::sync::Once::new();
    let instance = Instance::new(&InstanceDesc {
        api_validation: true,
        ..InstanceDesc::default()
    })
    .unwrap_or_else(|err| panic!("instance: {err}"));
    let Some(best) = instance.best_adapter() else {
        assert!(
            !gpu_required(),
            "{REQUIRE_GPU_VAR}=1 but this machine has no Vulkan 1.3 adapter"
        );
        return None;
    };
    match instance.create_device(best, desc) {
        Ok(device) => {
            NAMED.call_once(|| {
                use std::io::Write;
                let info = device.info();
                let _ = writeln!(
                    std::io::stderr(),
                    "Vulkan CTS runs on {:?} ({:?}, driver {:?}), validation layer {}",
                    info.name,
                    info.device_type,
                    info.driver_version,
                    if device.validation_layer() {
                        "on"
                    } else {
                        "not installed"
                    }
                );
            });
            Some(device)
        }
        Err(RhiError::NoAdapter) if !gpu_required() => None,
        Err(err) => panic!("device: {err}"),
    }
}

/// A device whose staging ring uses `backing`. Vulkan writes every chunk in place, so only
/// `Mapped` (and `Auto`) make one; a write-through ring is `wgpu`'s, and gives `None`.
pub fn device_on(backing: StagingBacking) -> Option<Device> {
    if backing == StagingBacking::WriteThrough {
        return None;
    }
    device_with(&DeviceDesc {
        staging: StagingDesc {
            backing,
            ..StagingDesc::default()
        },
        ..DeviceDesc::for_test()
    })
}

pub fn no_errors(device: &Device) {
    let errors = device.take_validation_errors();
    assert!(errors.is_empty(), "{errors:?}");
}

/// Records with `f` and submits on the graphics queue.
pub fn submit(device: &Device, f: impl FnOnce(&mut CommandEncoder)) -> u64 {
    let mut encoder = device.encoder(QueueKind::Graphics);
    f(&mut encoder);
    device
        .queue(QueueKind::Graphics)
        .submit(vec![encoder.finish()], &[], &[])
        .unwrap()
}

/// The kinds of the validation errors logged since the last take.
pub fn error_kinds(device: &Device) -> Vec<ValidationKind> {
    device
        .take_validation_errors()
        .into_iter()
        .map(|e| e.kind)
        .collect()
}

/// Runs `f` and returns how many validation errors it logged.
pub fn errors_during(device: &Device, f: impl FnOnce()) -> u64 {
    let before = device.validation_error_count();
    f();
    device.validation_error_count() - before
}

/// The usage every readable test buffer gets.
pub const RW: BufferUsage = BufferUsage::STORAGE
    .union(BufferUsage::COPY_SRC)
    .union(BufferUsage::COPY_DST);

/// A storage buffer the CPU can write and read back.
pub fn storage(device: &Device, size: u64) -> Buffer {
    device
        .create_buffer(&BufferDesc::new("cts.storage", size, RW))
        .unwrap()
}

/// A buffer created with `bytes` in it.
pub fn init(device: &Device, usage: BufferUsage, bytes: &[u8]) -> Buffer {
    device
        .create_buffer_init(
            &BufferDesc::new("cts.init", bytes.len() as u64, usage),
            bytes,
        )
        .unwrap()
}

pub fn buffer(device: &Device, size: u64, usage: BufferUsage) -> Buffer {
    device
        .create_buffer(&BufferDesc::new("cts.buffer", size, usage))
        .unwrap()
}

pub fn u32_bytes(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

pub fn u16_bytes(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

pub fn words(bytes: &[u8]) -> Vec<u32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| u32::from_le_bytes(*b))
        .collect()
}

/// `count` words of `buffer` from its start.
pub fn read_words(device: &Device, buffer: Buffer, count: u64) -> Vec<u32> {
    words(&device.read_buffer(buffer, 0, count * 4).unwrap())
}

/// A render target the CPU can read back.
pub fn target(device: &Device, width: u32, height: u32, format: Format) -> Texture {
    device
        .create_texture(&TextureDesc::d2(
            "cts.target",
            width,
            height,
            format,
            TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC | TextureUsage::COPY_DST,
        ))
        .unwrap()
}

/// xorshift64*, for deterministic data.
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }

    pub fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
}
