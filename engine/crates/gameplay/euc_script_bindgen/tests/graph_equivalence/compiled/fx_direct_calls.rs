//! Graph `fx_direct_calls` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xb93a9435081502fb`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `fx_direct_calls`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("fx_direct_calls", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xb93a9435081502fb;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec2(Vec2::new(0.5, -0.25)),
            Value::Vec4(Vec4::new(0.0, 0.0, 1.0, 0.0)),
            Value::Quat(Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 }),
            Value::Vec3(Vec3::new(1.0, 2.0, 3.0)),
            Value::Int(4),
            Value::Int(2),
            Value::Bool(false),
        ])
        .variable("t", PinType::Transform, Value::Transform(Transform::IDENTITY))
        .variable("v", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .variable("x", PinType::Float, Value::Float(0.0))
        .variable("n", PinType::Int, Value::Int(3))
        .host_items(&["probe::place", "probe::turn", "probe::weigh", "probe::scaled", "probe::id"])
        .entry(1, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .block(5)
        .block(6)
        .block(11)
        .block(12)
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::place".to_string()))
        .capability(HostCapability::CallFunction("probe::scaled".to_string()))
        .capability(HostCapability::CallFunction("probe::turn".to_string()))
        .capability(HostCapability::CallFunction("probe::weigh".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            if !ALL { f.charge_n(2)?; }
            // Block 0, from node 5.
            // node 4: variable "t"
            if ALL { f.charge()?; }
            let r4: Transform = f.var_as(0, rt::transform_of).map_err(|e| rt::at_node(4, e))?;
            if ALL {
                f.set(Reg(4), Value::Transform(r4));
            }
            // node 3: call "probe::place", directly
            if ALL { f.charge()?; }
            let a0 = r4;
            let a1 = Vec2::new(0.5, -0.25);
            let a2 = Vec4::new(0.0, 0.0, 1.0, 0.0);
            let f0_f = f.float(Reg(0));
            let a3 = f0_f;
            f.direct_call();
            let r3: Transform = crate::probe::api::place(a0, a1, a2, a3);
            if ALL {
                f.set(Reg(3), Value::Transform(r3));
            }
            // node 5: set variable "t"
            f.charge()?;
            f.store_var(0, Value::Transform(r3)).map_err(|e| rt::at_node(5, e))?;
            if !ALL { f.charge_over(3, &[(1, BlockId(0))])?; }
            // node 5: Copy
            if ALL { f.charge()?; }
            let r5: Transform = r3;
            if ALL {
                f.set(Reg(5), Value::Transform(r5));
            }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 6.
            // node 2: call "probe::turn", directly
            if ALL { f.charge()?; }
            let a0 = Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 };
            let a1 = Vec3::new(1.0, 2.0, 3.0);
            f.direct_call();
            let r2: Vec3 = crate::probe::api::turn(a0, a1);
            if ALL {
                f.set(Reg(2), Value::Vec3(r2));
            }
            // node 6: set variable "v"
            f.charge()?;
            f.store_var(1, Value::Vec3(r2)).map_err(|e| rt::at_node(6, e))?;
            if !ALL { f.charge_over(3, &[(1, BlockId(1))])?; }
            // node 6: Copy
            if ALL { f.charge()?; }
            let r6: Vec3 = r2;
            if ALL {
                f.set(Reg(6), Value::Vec3(r6));
            }
            f.end_block(BlockId(1));
            if ALL { f.charge()?; }
            // Block 2, from node 11.
            // node 9: call "probe::scaled", directly
            if ALL { f.charge()?; }
            let a0 = 4;
            let a1 = f0_f;
            let cx = f.direct_call();
            let a0 = rt::arg_i32(a0).map_err(|e| rt::at_node(9, rt::arg_failed("probe::scaled", "n", e)))?;
            let a1 = a1 as f32;
            let r9: f64 = f64::from(crate::probe::api::scaled(rt::lend(&*cx), a0, a1));
            if ALL {
                f.set(Reg(9), Value::Float(r9));
            }
            // node 10: call "probe::weigh", directly
            f.charge()?;
            let a0 = r9;
            let a1 = 2;
            let cx = f.direct_call();
            let a1 = rt::arg_u32(a1).map_err(|e| rt::at_node(10, rt::arg_failed("probe::weigh", "y", e)))?;
            let r10: f64 = crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx));
            if ALL {
                f.set(Reg(10), Value::Float(r10));
            }
            // node 11: set variable "x"
            f.charge()?;
            f.store_var(2, Value::Float(r10)).map_err(|e| rt::at_node(11, e))?;
            if !ALL { f.charge_over(4, &[(1, BlockId(2))])?; }
            // node 11: Copy
            if ALL { f.charge()?; }
            let r11: f64 = r10;
            if ALL {
                f.set(Reg(11), Value::Float(r11));
            }
            f.end_block(BlockId(2));
            if ALL { f.charge()?; }
            // Block 3, from node 12.
            // node 7: variable "n"
            if ALL { f.charge()?; }
            let r7: i64 = f.var_as(3, rt::int_of).map_err(|e| rt::at_node(7, e))?;
            if ALL {
                f.set(Reg(7), Value::Int(r7));
            }
            // node 8: call "probe::id", directly
            if ALL { f.charge()?; }
            let a0 = r7;
            let a1 = false;
            f.direct_call();
            let r8: i64 = crate::probe::api::id(a0, a1);
            if ALL {
                f.set(Reg(8), Value::Int(r8));
            }
            // node 12: set variable "n"
            f.charge()?;
            f.store_var(3, Value::Int(r8)).map_err(|e| rt::at_node(12, e))?;
            if !ALL { f.charge_end(2, BlockId(3))?; }
            // node 12: Copy
            if ALL { f.charge()?; }
            let r12: i64 = r8;
            if ALL {
                f.set(Reg(12), Value::Int(r12));
            }
            f.end_block(BlockId(3));
            if ALL { f.charge()?; }
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
