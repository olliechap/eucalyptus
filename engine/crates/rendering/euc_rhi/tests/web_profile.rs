//! RHI-35: `EUC_RHI_WEB_PROFILE` reaches test devices only. The check runs in a child process
//! with the variable set, so no other test in this binary sees it.

use euc_rhi::{
    BindGroupLayoutDesc, BindGroupLayoutEntry, BindingType, ComputePipelineDesc, Device,
    DeviceDesc, PipelineDesc, PipelineStatus, ShaderLibrary, ShaderStages, WEB_PROFILE_VAR,
};
use std::process::Command;

const CHILD: &str = "EUC_RHI_WEB_PROFILE_CHILD";

#[test]
fn the_variable_reaches_only_test_devices() {
    let status = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "child_with_the_variable_set",
            "--nocapture",
            "--test-threads",
            "1",
        ])
        .env(CHILD, "1")
        .env(WEB_PROFILE_VAR, "1")
        .status()
        .unwrap();
    assert!(status.success(), "the child failed: {status}");
}

/// Runs only as the child above.
#[test]
fn child_with_the_variable_set() {
    if std::env::var(CHILD).is_err() {
        return;
    }
    assert!(
        !DeviceDesc::default().web_profile,
        "a plain description never reads it"
    );
    assert!(DeviceDesc::for_test().web_profile);
    let Some(test) = Device::headless_for_test() else {
        return;
    };
    assert!(test.web_profile());
    let caps = test.caps();
    assert_eq!(
        caps.push_constant_bytes, 0,
        "no immediates under the profile"
    );
    assert!(!caps.multi_draw_indirect_count);
    assert!(!caps.wireframe);
    assert_eq!(caps.max_storage_buffers_per_stage, 8);
    let plain = Device::headless().expect("a second device on the same adapter");
    assert!(
        !plain.web_profile(),
        "a device made outside the test constructors"
    );
}

/// VER-42 (reviews/p4w-pr914-review.md C1): a lifted storage count is for the wgpu device
/// alone. A 9-buffer compute compiles, while the caps the engine reads keep the page's 8, so it
/// takes a page's fallbacks.
#[test]
fn a_lifted_count_compiles_past_the_page_limit_and_the_caps_keep_it() {
    let mut desc = DeviceDesc::for_test();
    desc.web_profile = true;
    desc.web_profile_storage_per_stage = Some(32);
    let Some(device) = Device::for_test(Device::headless_with(&desc)) else {
        return;
    };
    assert_eq!(device.caps().max_storage_buffers_per_stage, 8);
    let layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc::new(
            "test.nine_storage",
            (0..9)
                .map(|i| {
                    BindGroupLayoutEntry::new(i, ShaderStages::COMPUTE, BindingType::STORAGE_READ)
                })
                .collect(),
        ))
        .unwrap();
    let library = ShaderLibrary::new();
    let source = (0..9)
        .map(|i| format!("@group(0) @binding({i}) var<storage, read> b{i}: array<u32>;\n"))
        .collect::<String>()
        + "@compute @workgroup_size(1) fn main() { _ = b0[0] + b1[0] + b2[0] + b3[0] + b4[0] + b5[0] + b6[0] + b7[0] + b8[0]; }";
    let pipeline = device.pipeline_cache().get_or_create_blocking(
        &PipelineDesc::Compute(ComputePipelineDesc {
            label: "test.nine_storage".into(),
            shader: library.stage(&source, "main"),
            layouts: vec![layout],
            push_constant_bytes: 0,
        }),
        &library,
    );
    assert_eq!(
        device.pipeline_cache().status(pipeline),
        PipelineStatus::Ready
    );
    assert_eq!(device.validation_error_count(), 0);
}
