//! REFL-17: a call through `Value`s allocates nothing beyond what its values need. Its own test
//! binary, because it installs a counting global allocator.

use euc_memory::CountingAllocator;
use euc_reflect::{script_api, CallFrame, ContextSlot, Reflect, ScriptMethods, Value};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

#[derive(Reflect, Debug, PartialEq)]
pub struct Dial {
    pub turns: i64,
}

/// A host value lent as context.
pub struct Ticks(pub i64);

#[script_api(call)]
impl Dial {
    pub fn turn(&mut self, by: i64, #[script_api(context)] ticks: &mut Ticks) -> i64 {
        ticks.0 += 1;
        self.turns += by;
        self.turns
    }
}

#[test]
fn a_call_with_number_arguments_allocates_nothing() {
    let info = &<Dial as ScriptMethods>::SCRIPT_METHODS[0];
    let mut dial = Dial { turns: 1 };
    let mut ticks = Ticks(0);
    let mut args = [Value::I64(2)];
    // Warm up once outside the count (the first call may touch lazily set up state).
    let mut slots = [ContextSlot::new(&mut ticks)];
    let mut frame = CallFrame::new(&mut args)
        .with_receiver(&mut dial)
        .with_context(&mut slots);
    assert_eq!(info.call(&mut frame).unwrap(), Value::I64(3));
    let (out, allocations) = GLOBAL.measure(|| {
        let mut last = Value::Unit;
        for _ in 0..100 {
            last = info.call(&mut frame).unwrap();
        }
        last
    });
    assert_eq!(out, Value::I64(203));
    assert_eq!(allocations, 0, "a call allocated");
    assert_eq!(ticks.0, 101);
    assert_eq!(dial, Dial { turns: 203 });
}
