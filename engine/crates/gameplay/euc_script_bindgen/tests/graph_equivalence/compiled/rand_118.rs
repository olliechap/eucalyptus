//! Graph `rand_118` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x8036a6efecb5c0a4`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_118`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_118", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x8036a6efecb5c0a4;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Int(7),
            Value::Int(2),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Float, Value::Float(0.0))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::new(0.125, -1.0, -3.25)))
        .variable("v2", PinType::Vec3, Value::Vec3(Vec3::new(0.0, -3.25, -1.0)))
        .do_once(12, false)
        .host_items(&["p.quat", "p.vec4"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .block(3)
        .block(4)
        .block(12)
        .block(12)
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 3.
                // node 3: set variable "v2"
                f.charge()?;
                f.store_var(2, Value::Vec3(Vec3::ZERO)).map_err(|e| rt::at_node(3, e))?;
                if !ALL { f.charge_over(5, &[(1, BlockId(0))])?; }
                // node 3: Copy
                if ALL { f.charge()?; }
                let r2: Vec3 = Vec3::ZERO;
                if ALL {
                    f.set(Reg(2), Value::Vec3(r2));
                }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 4.
                // node 6: IntMul
                if ALL { f.charge()?; }
                let r4: i64 = i64::wrapping_mul(7, 2);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                // node 5: Int to Float
                if ALL { f.charge()?; }
                let r17: f64 = rt::widen(r4);
                if ALL {
                    f.set(Reg(17), Value::Float(r17));
                }
                // node 9: get "p.vec4"
                if ALL { f.charge()?; }
                let r10: Vec4 = rt::vec4_of(&f.host_value(1, PinType::Vec4).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(10), Value::Vec4(r10));
                }
                // node 10: get "p.vec4"
                f.charge()?;
                let r11: Vec4 = rt::vec4_of(&f.host_value(1, PinType::Vec4).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(11), Value::Vec4(r11));
                }
                if !ALL { f.charge_n(5)?; }
                // node 8: Vec4Add
                if ALL { f.charge()?; }
                let r9: Vec4 = r10 + r11;
                if ALL {
                    f.set(Reg(9), Value::Vec4(r9));
                }
                // node 7: Break Vec4
                if ALL { f.charge()?; }
                let r5: f64 = f64::from(r9.x);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                let r6: f64 = f64::from(r9.y);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: f64 = f64::from(r9.z);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: f64 = f64::from(r9.w);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                // node 11: time
                if ALL { f.charge()?; }
                let r12: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                let r13: i64 = f.tick();
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 5: Make Quat
                if ALL { f.charge()?; }
                let r3: Quat = rt::quat_make(r17 as f32, 0.0, r6 as f32, r12 as f32);
                if ALL {
                    f.set(Reg(3), Value::Quat(r3));
                }
                // node 4: set "p.quat"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Quat(r3)).map_err(|e| rt::at_node(4, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1)), (1, BlockId(2))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 12.
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                match f.do_once(0, false, None)? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 12.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.do_once(0, true, None)? { Some(next) => next, None => return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
