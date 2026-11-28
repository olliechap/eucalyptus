//! REFL-19: a math value written over a value of its own shape allocates nothing, and so does a
//! call that takes and returns a `Vec3` through a reused result slot. Its own test binary,
//! because it installs a counting global allocator.

use euc_math::{Transform, Vec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_reflect::{script_api, CallFrame, FromReflect, Reflect, Value};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

/// Moves `at` along `dir` by `by`.
#[script_api(call, path = "fixture::step")]
pub fn step(at: Vec3, dir: &Vec3, by: f32) -> Vec3 {
    at + *dir * by
}

#[test]
fn to_value_in_reuses_a_matching_value() {
    let mut out = Transform::IDENTITY.as_value();
    let mut pos = WorldPos::ORIGIN.as_value();
    let ((), allocations) = GLOBAL.measure(|| {
        for n in 0..100 {
            let mut t = Transform::IDENTITY;
            t.translation.x = n as f32;
            t.to_value_in(&mut out);
            let mut p = WorldPos::ORIGIN;
            p.0.z = f64::from(n);
            p.to_value_in(&mut pos);
        }
    });
    assert_eq!(allocations, 0, "writing over a matching value allocated");
    assert_eq!(Transform::from_value(&out).unwrap().translation.x, 99.0);
    assert_eq!(WorldPos::from_value(&pos).unwrap().0.z, 99.0);
}

#[test]
fn a_vec3_call_with_a_result_slot_allocates_nothing() {
    let info = euc_reflect::fn_info!(step);
    let mut args = [
        Vec3::ZERO.as_value(),
        Vec3::new(0.0, 0.0, 1.0).as_value(),
        Value::F32(0.5),
    ];
    let mut result = Value::Unit;
    // Warm up once outside the count: the first call shapes the result slot.
    info.call(&mut CallFrame::new(&mut args).with_result(&mut result))
        .unwrap();
    let ((), allocations) = GLOBAL.measure(|| {
        for _ in 0..100 {
            let at = Vec3::from_value(&result).unwrap();
            at.to_value_in(&mut args[0]);
            info.call(&mut CallFrame::new(&mut args).with_result(&mut result))
                .unwrap();
        }
    });
    assert_eq!(allocations, 0, "a Vec3 call allocated");
    assert_eq!(
        Vec3::from_value(&result).unwrap(),
        Vec3::new(0.0, 0.0, 50.5)
    );
}
