//! Instance, adapters and capabilities: listing, picking, the caps a `wgpu`-class backend
//! promises, and the JSON capability report.

use crate::target::*;

use crate::util::*;

fn instance() -> Option<Instance> {
    match Instance::new(&InstanceDesc::default()) {
        Ok(instance) if !instance.adapters().is_empty() => Some(instance),
        // No adapter skips, unless EUC_REQUIRE_GPU=1 (VER-21).
        Ok(_) | Err(RhiError::NoAdapter) => {
            assert!(
                !gpu_required(),
                "{REQUIRE_GPU_VAR}=1 but this machine has no GPU adapter"
            );
            None
        }
        Err(err) => panic!("instance: {err}"),
    }
}

#[test]
fn instance_desc_defaults_to_auto_without_api_validation() {
    let desc = InstanceDesc::default();
    assert_eq!(desc.backend, BackendPreference::Auto);
    assert!(!desc.api_validation);
}

#[test]
fn adapter_ids_number_the_list_in_order() {
    let Some(instance) = instance() else { return };
    for (i, adapter) in instance.adapters().iter().enumerate() {
        assert_eq!(adapter.id, AdapterId(i as u32));
    }
}

#[test]
fn adapters_are_listed_the_same_way_twice() {
    let Some(instance) = instance() else { return };
    assert_eq!(instance.adapters(), instance.adapters());
}

#[test]
fn best_adapter_is_one_of_the_list() {
    let Some(instance) = instance() else { return };
    let best = instance
        .best_adapter()
        .expect("a best adapter when any exist");
    assert!((best.0 as usize) < instance.adapters().len());
}

#[test]
fn best_adapter_prefers_hardware_over_software() {
    let Some(instance) = instance() else { return };
    let adapters = instance.adapters();
    let best = &adapters[instance.best_adapter().unwrap().0 as usize];
    if adapters.iter().any(|a| !a.is_software()) {
        assert!(!best.is_software(), "{} picked over hardware", best.name);
    }
    if adapters
        .iter()
        .any(|a| a.device_type == DeviceType::Discrete)
    {
        assert_eq!(best.device_type, DeviceType::Discrete);
    }
}

#[test]
fn a_device_opens_on_the_best_adapter() {
    let Some(instance) = instance() else { return };
    let id = instance.best_adapter().unwrap();
    let device = instance.create_device(id, &DeviceDesc::for_test()).unwrap();
    let listed = &instance.adapters()[id.0 as usize];
    assert_eq!(device.info().name, listed.name);
    assert_eq!(device.info().id, id);
    assert!(!device.is_lost());
}

#[test]
fn an_unknown_adapter_id_is_an_error() {
    let Some(instance) = instance() else { return };
    let past = AdapterId(instance.adapters().len() as u32 + 7);
    assert!(instance
        .create_device(past, &DeviceDesc::for_test())
        .is_err());
}

#[test]
fn probe_lists_adapters_with_caps() {
    let Some(device) = device() else { return };
    let adapters = probe();
    assert!(!adapters.is_empty());
    assert!(adapters.iter().any(|a| a.name == device.info().name));
}

wgpu_only! {
    #[test]
    fn wgpu_class_backends_report_tier_t0_at_most() {
        let Some(device) = device() else { return };
        let caps = device.caps();
        assert_eq!(caps.tier, FeatureTier::T0);
        assert!(!caps.mesh_shaders && !caps.ray_query && !caps.ray_pipelines);
        assert!(!caps.async_compute, "one queue on wgpu");
        assert_eq!(caps.low_latency, LatencyBackend::Fallback);
    }
}

#[test]
fn feature_tiers_are_ordered() {
    assert!(FeatureTier::T0 < FeatureTier::T1);
    assert!(FeatureTier::T1 < FeatureTier::T2);
    assert_eq!(
        [FeatureTier::T2, FeatureTier::T0, FeatureTier::T1]
            .iter()
            .max(),
        Some(&FeatureTier::T2)
    );
}

#[test]
fn timestamp_period_is_zero_exactly_without_timestamps() {
    let Some(device) = device() else { return };
    let caps = device.caps();
    if caps.timestamps {
        assert!(caps.timestamp_period_ns > 0.0, "{caps:?}");
    } else {
        assert_eq!(caps.timestamp_period_ns, 0.0);
    }
}

#[test]
fn bindless_slots_are_zero_exactly_without_bindless() {
    let Some(device) = device() else { return };
    let caps = device.caps();
    if caps.bindless {
        assert!(caps.max_bindless_resources > 0);
    } else {
        assert_eq!(caps.max_bindless_resources, 0);
    }
}

#[test]
fn push_constant_bytes_stay_within_the_spec_block() {
    let Some(device) = device() else { return };
    assert!(device.caps().push_constant_bytes <= MAX_PUSH_CONSTANT_BYTES);
    assert_eq!(MAX_PUSH_CONSTANT_BYTES, 128);
}

#[test]
fn timestamps_in_encoders_imply_pass_timestamps() {
    let Some(device) = device() else { return };
    let caps = device.caps();
    if caps.timestamps_in_encoders {
        assert!(caps.timestamps);
    }
}

wgpu_only! {
    #[test]
    fn dedicated_memory_is_zero_on_wgpu() {
        // The module spec: wgpu does not report an adapter's memory, so it is always 0 for now.
        let Some(device) = device() else { return };
        assert_eq!(device.info().dedicated_memory_bytes, 0);
    }
}

#[test]
fn device_caps_match_its_adapter_info() {
    let Some(device) = device() else { return };
    assert_eq!(&device.info().caps, device.caps());
}

#[test]
fn cpu_adapters_count_as_software() {
    let Some(instance) = instance() else { return };
    for adapter in instance.adapters() {
        if adapter.device_type == DeviceType::Cpu || adapter.vendor == GpuVendor::Software {
            assert!(adapter.is_software(), "{}", adapter.name);
        }
    }
}

#[test]
fn pci_vendor_ids_name_their_makers() {
    assert_eq!(
        GpuVendor::from_pci(0x10de, DeviceType::Discrete),
        GpuVendor::Nvidia
    );
    assert_eq!(
        GpuVendor::from_pci(0x1002, DeviceType::Discrete),
        GpuVendor::Amd
    );
    assert_eq!(
        GpuVendor::from_pci(0x8086, DeviceType::Integrated),
        GpuVendor::Intel
    );
    assert_eq!(
        GpuVendor::from_pci(0x0bad_f00d, DeviceType::Discrete),
        GpuVendor::Other(0x0bad_f00d)
    );
}

#[test]
fn vendor_type_and_backend_names_are_distinct() {
    let vendors = [
        GpuVendor::Nvidia,
        GpuVendor::Amd,
        GpuVendor::Intel,
        GpuVendor::Apple,
        GpuVendor::Arm,
        GpuVendor::Qualcomm,
        GpuVendor::Software,
    ];
    let types = [
        DeviceType::Discrete,
        DeviceType::Integrated,
        DeviceType::Virtual,
        DeviceType::Cpu,
        DeviceType::Other,
    ];
    let backends = [
        BackendKind::Vulkan,
        BackendKind::Dx12,
        BackendKind::Metal,
        BackendKind::Gl,
        BackendKind::WebGpu,
        BackendKind::Noop,
    ];
    fn distinct(names: Vec<&'static str>) {
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len(), "{names:?}");
        assert!(names.iter().all(|n| !n.is_empty()));
    }
    distinct(vendors.iter().map(|v| v.name()).collect());
    distinct(types.iter().map(|t| t.name()).collect());
    distinct(backends.iter().map(|b| b.name()).collect());
}

#[test]
fn caps_json_is_valid_and_carries_the_fields() {
    let Some(device) = device() else { return };
    let caps = device.caps();
    let json: serde_json::Value = serde_json::from_str(&caps.to_json()).unwrap();
    assert_eq!(json["compute"], caps.compute);
    assert_eq!(json["bindless"], caps.bindless);
    assert_eq!(json["timestamps"], caps.timestamps);
    assert_eq!(json["max_buffer_size"], caps.max_buffer_size);
    assert_eq!(json["max_color_attachments"], caps.max_color_attachments);
}

#[test]
fn adapter_json_is_valid_and_carries_its_caps() {
    let Some(device) = device() else { return };
    let info = device.info();
    let json: serde_json::Value = serde_json::from_str(&info.to_json()).unwrap();
    assert_eq!(json["name"], info.name.as_str());
    assert_eq!(json["vendor_id"], info.vendor_id);
    assert_eq!(json["caps"]["compute"], info.caps.compute);
    let device_json: serde_json::Value = serde_json::from_str(&device.info_json()).unwrap();
    assert_eq!(device_json["name"], info.name.as_str());
}

#[test]
fn json_quote_round_trips_through_a_json_parser() {
    for text in [
        "",
        "plain",
        "quote \" inside",
        "back\\slash",
        "line\nbreak\ttab\r",
        "control \u{1} \u{1f}",
        "unicode é ✓",
    ] {
        let quoted = json_quote(text);
        let parsed: String =
            serde_json::from_str(&quoted).unwrap_or_else(|e| panic!("{quoted}: {e}"));
        assert_eq!(parsed, text);
    }
}
