//! RHI-35: `EUC_RHI_WEB_PROFILE` reaches test devices only. The check runs in a child process
//! with the variable set, so no other test in this binary sees it.

use euc_rhi::{Device, DeviceDesc, WEB_PROFILE_VAR};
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
