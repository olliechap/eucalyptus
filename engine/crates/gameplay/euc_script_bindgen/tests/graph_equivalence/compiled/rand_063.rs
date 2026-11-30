//! Graph `rand_063` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x51144bb9451cd9cd`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_063`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_063", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x51144bb9451cd9cd;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(1e-7),
        ])
        .variable("v0", PinType::Float, Value::Float(0.0))
        .variable("v1", PinType::Vec2, Value::Vec2(Vec2::new(-3.25, -1.0)))
        .host_items(&["p.vec4", "p.float", "probe::weigh", "p.vec3", "probe::scaled"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(3)
        .block(5)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("probe::scaled".to_string()))
        .capability(HostCapability::CallFunction("probe::weigh".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 3.
            if !ALL { f.charge_n(2)?; }
            // node 4: time
            if ALL { f.charge()?; }
            let r1: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(1), Value::Float(r1));
            }
            let r2: i64 = f.tick();
            if ALL {
                f.set(Reg(2), Value::Int(r2));
            }
            // node 3: set variable "v0"
            if ALL { f.charge()?; }
            f.store_var(0, Value::Float(r1)).map_err(|e| rt::at_node(3, e))?;
            if !ALL { f.charge_end(2, BlockId(0))?; }
            // node 3: Copy
            if ALL { f.charge()?; }
            let r0: f64 = r1;
            if ALL {
                f.set(Reg(0), Value::Float(r0));
            }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 5.
            if !ALL { f.charge_n(2)?; }
            // node 9: time
            if ALL { f.charge()?; }
            let r6: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(6), Value::Float(r6));
            }
            let r7: i64 = f.tick();
            if ALL {
                f.set(Reg(7), Value::Int(r7));
            }
            // node 10: get "p.float"
            if ALL { f.charge()?; }
            let r8: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(10, e))?);
            if ALL {
                f.set(Reg(8), Value::Float(r8));
            }
            if !ALL { f.charge_n(5)?; }
            // node 8: FloatLerp
            if ALL { f.charge()?; }
            let r5: f64 = rt::float_lerp(r6, r8, 0.0);
            if ALL {
                f.set(Reg(5), Value::Float(r5));
            }
            // node 4: time
            if ALL { f.charge()?; }
            let r1: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(1), Value::Float(r1));
            }
            let r2: i64 = f.tick();
            if ALL {
                f.set(Reg(2), Value::Int(r2));
            }
            // node 12: variable "v0"
            if ALL { f.charge()?; }
            let r10: f64 = rt::float_of(&f.var(0).map_err(|e| rt::at_node(12, e))?);
            if ALL {
                f.set(Reg(10), Value::Float(r10));
            }
            // node 13: time
            if ALL { f.charge()?; }
            let r11: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(11), Value::Float(r11));
            }
            let r12: i64 = f.tick();
            if ALL {
                f.set(Reg(12), Value::Int(r12));
            }
            // node 11: call "probe::weigh", directly
            if ALL { f.charge()?; }
            let a0 = r10;
            let a1 = r12;
            let cx = f.direct_call();
            let a1 = rt::arg_u32(a1).map_err(|e| rt::at_node(11, rt::arg_failed("probe::weigh", "y", e)))?;
            let r9: f64 = crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx));
            if ALL {
                f.set(Reg(9), Value::Float(r9));
            }
            if !ALL { f.charge_n(2)?; }
            // node 7: Make Vec4
            if ALL { f.charge()?; }
            let r4: Vec4 = Vec4::new(r5 as f32, r6 as f32, r1 as f32, r9 as f32);
            if ALL {
                f.set(Reg(4), Value::Vec4(r4));
            }
            // node 15: get "p.float"
            if ALL { f.charge()?; }
            let r14: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(15, e))?);
            if ALL {
                f.set(Reg(14), Value::Float(r14));
            }
            // node 17: get "p.vec3"
            f.charge()?;
            let r18: Vec3 = rt::vec3_of(&f.host_value(3, PinType::Vec3).map_err(|e| rt::at_node(17, e))?);
            if ALL {
                f.set(Reg(18), Value::Vec3(r18));
            }
            if !ALL { f.charge_n(3)?; }
            // node 16: BreakVec3
            if ALL { f.charge()?; }
            let r15: f64 = f64::from(r18.x);
            if ALL {
                f.set(Reg(15), Value::Float(r15));
            }
            let r16: f64 = f64::from(r18.y);
            if ALL {
                f.set(Reg(16), Value::Float(r16));
            }
            let r17: f64 = f64::from(r18.z);
            if ALL {
                f.set(Reg(17), Value::Float(r17));
            }
            // node 19: time
            if ALL { f.charge()?; }
            let r20: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(20), Value::Float(r20));
            }
            let r21: i64 = f.tick();
            if ALL {
                f.set(Reg(21), Value::Int(r21));
            }
            // node 18: call "probe::scaled", directly
            if ALL { f.charge()?; }
            let a0 = r7;
            let a1 = r20;
            let cx = f.direct_call();
            let a0 = rt::arg_i32(a0).map_err(|e| rt::at_node(18, rt::arg_failed("probe::scaled", "n", e)))?;
            let a1 = a1 as f32;
            let r19: f64 = f64::from(crate::probe::api::scaled(rt::lend(&*cx), a0, a1));
            if ALL {
                f.set(Reg(19), Value::Float(r19));
            }
            if !ALL { f.charge_n(3)?; }
            // node 14: Make Vec4
            if ALL { f.charge()?; }
            let r13: Vec4 = Vec4::new(r14 as f32, r17 as f32, r19 as f32, 1e-7);
            if ALL {
                f.set(Reg(13), Value::Vec4(r13));
            }
            // node 6: Vec4Sub
            if ALL { f.charge()?; }
            let r3: Vec4 = r4 - r13;
            if ALL {
                f.set(Reg(3), Value::Vec4(r3));
            }
            // node 5: set "p.vec4"
            if ALL { f.charge()?; }
            f.host_set(0, Value::Vec4(r3)).map_err(|e| rt::at_node(5, e))?;
            f.end_block(BlockId(1));
            f.charge()?;
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
