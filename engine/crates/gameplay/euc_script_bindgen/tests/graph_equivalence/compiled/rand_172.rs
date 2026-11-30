//! Graph `rand_172` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x5186f44123bdd548`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_172`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_172", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x5186f44123bdd548;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Int(0),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(-0.0),
            Value::Float(0.0),
            Value::Int(13),
            Value::Int(0),
            Value::Int(0),
        ])
        .variable("v0", PinType::Float, Value::Float(0.001))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .variable("v2", PinType::Vec2, Value::Vec2(Vec2::new(0.0, -3.25)))
        .delay(11)
        .host_items(&["probe::twice", "p.vec3", "p.quat", "fx.spin"])
        .events(&["e0", "e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(3)), &[])
        .block(3)
        .block(4)
        .block(5)
        .block(6)
        .block(9)
        .block(10)
        .delay_block(11, 0, None)
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.spin".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 3.
                // node 3: call "probe::twice"
                f.charge()?;
                let r0: i64 = rt::int_of(&f.host_call_value(0, &[], PinType::Int).map_err(|e| rt::at_node(3, e))?);
                f.set(Reg(0), Value::Int(r0));
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 4.
                // node 4: set "p.vec3"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Vec3(Vec3::ZERO)).map_err(|e| rt::at_node(4, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 5.
                // node 5: emit "e0"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(5, e))?;
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 6.
                // node 8: get "p.quat"
                f.charge()?;
                let r2: Quat = rt::quat_of(&f.host_value(2, PinType::Quat).map_err(|e| rt::at_node(8, e))?);
                if ALL {
                    f.set(Reg(2), Value::Quat(r2));
                }
                // node 7: call "fx.spin"
                f.charge()?;
                let r1: Quat = rt::quat_of(&f.host_call_value(3, &[Value::Quat(r2), Value::Float(-0.0)], PinType::Quat).map_err(|e| rt::at_node(7, e))?);
                if ALL {
                    f.set(Reg(1), Value::Quat(r1));
                }
                // node 6: set "p.quat"
                f.charge()?;
                f.host_set(2, Value::Quat(r1)).map_err(|e| rt::at_node(6, e))?;
                if !ALL { f.charge_over(3, &[(0, BlockId(3))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 9.
                // node 9: Int to Float
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let r9: f64 = f0_f;
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                // node 9: set variable "v0"
                if ALL { f.charge()?; }
                f.store_var(0, Value::Float(r9)).map_err(|e| rt::at_node(9, e))?;
                if !ALL { f.charge_over(3, &[(1, BlockId(4))])?; }
                // node 9: Copy
                if ALL { f.charge()?; }
                let r3: f64 = r9;
                if ALL {
                    f.set(Reg(3), Value::Float(r3));
                }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 10.
                // node 10: emit "e1"
                if ALL { f.charge()?; }
                f.emit(1).map_err(|e| rt::at_node(10, e))?;
                if !ALL { f.charge_over(5, &[(0, BlockId(5)), (4, BlockId(6))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 11.
                // node 14: IntMul
                if ALL { f.charge()?; }
                let r6: i64 = i64::wrapping_mul(0, 0);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 13: IntRem
                if ALL { f.charge()?; }
                let r5: i64 = rt::int_rem(13, r6);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 12: IntRem
                if ALL { f.charge()?; }
                let f0_i = f.int(Reg(0));
                let r4: i64 = rt::int_rem(f0_i, r5);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                match f.delay(0, r4, None)? { Some(next) => next, None => return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
