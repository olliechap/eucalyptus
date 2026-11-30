//! Graph `rand_126` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x72a07ea65fb1459a`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_126`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_126", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x72a07ea65fb1459a;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(300),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.5),
        ])
        .variable("v0", PinType::Quat, Value::Quat(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }))
        .variable("v1", PinType::Vec2, Value::Vec2(Vec2::new(-3.25, -1.0)))
        .variable("v2", PinType::Int, Value::Int(2147483648))
        .variable("v3", PinType::Float, Value::Float(2.25))
        .host_items(&["probe::bump", "p.int", "p.bool", "p.vec2", "p.float"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(1)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(2)), &[])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(3)), &[])
        .block(5)
        .block(7)
        .block(15)
        .block(22)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            if !ALL { f.charge_n(2)?; }
            // Block 0, from node 5.
            // node 6: variable "v1"
            if ALL { f.charge()?; }
            let r3: Vec2 = f.var_as(1, rt::vec2_of).map_err(|e| rt::at_node(6, e))?;
            if ALL {
                f.set(Reg(3), Value::Vec2(r3));
            }
            // node 5: set variable "v1"
            if ALL { f.charge()?; }
            f.store_var(1, Value::Vec2(r3)).map_err(|e| rt::at_node(5, e))?;
            if !ALL { f.charge_end(2, BlockId(0))?; }
            // node 5: Copy
            if ALL { f.charge()?; }
            let r2: Vec2 = r3;
            if ALL {
                f.set(Reg(2), Value::Vec2(r2));
            }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            return Ok(None)
        }
        1 => {
            if !ALL { f.charge_n(2)?; }
            // Block 1, from node 7.
            // node 11: variable "v2"
            if ALL { f.charge()?; }
            let r8: i64 = f.var_as(2, rt::int_of).map_err(|e| rt::at_node(11, e))?;
            if ALL {
                f.set(Reg(8), Value::Int(r8));
            }
            // node 12: get "p.int"
            if ALL { f.charge()?; }
            let r9: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(12, e))?);
            if ALL {
                f.set(Reg(9), Value::Int(r9));
            }
            if !ALL { f.charge_n(7)?; }
            // node 10: IntMul
            if ALL { f.charge()?; }
            let r7: i64 = i64::wrapping_mul(r8, r9);
            if ALL {
                f.set(Reg(7), Value::Int(r7));
            }
            // node 14: variable "v2"
            if ALL { f.charge()?; }
            let r11: i64 = f.var_as(2, rt::int_of).map_err(|e| rt::at_node(14, e))?;
            if ALL {
                f.set(Reg(11), Value::Int(r11));
            }
            // node 13: IntSub
            if ALL { f.charge()?; }
            let r10: i64 = i64::wrapping_sub(r7, r11);
            if ALL {
                f.set(Reg(10), Value::Int(r10));
            }
            // node 9: IntMul
            if ALL { f.charge()?; }
            let r6: i64 = i64::wrapping_mul(r7, r10);
            if ALL {
                f.set(Reg(6), Value::Int(r6));
            }
            // node 8: Int to Float
            if ALL { f.charge()?; }
            let r35: f64 = rt::widen(r6);
            if ALL {
                f.set(Reg(35), Value::Float(r35));
            }
            // node 8: FloatRound
            if ALL { f.charge()?; }
            let r5: i64 = rt::round_to_int(r35);
            if ALL {
                f.set(Reg(5), Value::Int(r5));
            }
            // node 7: call "probe::bump", directly
            if ALL { f.charge()?; }
            let a0 = r5;
            let a1 = 300;
            let cx = f.direct_call();
            let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(7, rt::arg_failed("probe::bump", "by", e)))?;
            let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(7, rt::arg_failed("probe::bump", "tag", e)))?;
            let r4: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
            if ALL {
                f.set(Reg(4), Value::Int(r4));
            }
            f.end_block(BlockId(1));
            f.charge()?;
            return Ok(None)
        }
        2 => {
            if !ALL { f.charge_n(2)?; }
            // Block 2, from node 15.
            // node 17: Break Quat
            if ALL { f.charge()?; }
            let r13: f64 = f64::from(Quat::IDENTITY.x);
            if ALL {
                f.set(Reg(13), Value::Float(r13));
            }
            let r14: f64 = f64::from(Quat::IDENTITY.y);
            if ALL {
                f.set(Reg(14), Value::Float(r14));
            }
            let r15: f64 = f64::from(Quat::IDENTITY.z);
            if ALL {
                f.set(Reg(15), Value::Float(r15));
            }
            let r16: f64 = f64::from(Quat::IDENTITY.w);
            if ALL {
                f.set(Reg(16), Value::Float(r16));
            }
            // node 20: get "p.vec2"
            if ALL { f.charge()?; }
            let r20: Vec2 = rt::vec2_of(&f.host_value(3, PinType::Vec2).map_err(|e| rt::at_node(20, e))?);
            if ALL {
                f.set(Reg(20), Value::Vec2(r20));
            }
            // node 21: get "p.vec2"
            f.charge()?;
            let r21: Vec2 = rt::vec2_of(&f.host_value(3, PinType::Vec2).map_err(|e| rt::at_node(21, e))?);
            if ALL {
                f.set(Reg(21), Value::Vec2(r21));
            }
            if !ALL { f.charge_n(4)?; }
            // node 19: Vec2Add
            if ALL { f.charge()?; }
            let r19: Vec2 = r20 + r21;
            if ALL {
                f.set(Reg(19), Value::Vec2(r19));
            }
            // node 18: Break Vec2
            if ALL { f.charge()?; }
            let r17: f64 = f64::from(r19.x);
            if ALL {
                f.set(Reg(17), Value::Float(r17));
            }
            let r18: f64 = f64::from(r19.y);
            if ALL {
                f.set(Reg(18), Value::Float(r18));
            }
            // node 16: Gt
            if ALL { f.charge()?; }
            let r12: bool = r15 > r18;
            if ALL {
                f.set(Reg(12), Value::Bool(r12));
            }
            // node 15: set "p.bool"
            if ALL { f.charge()?; }
            f.host_set(2, Value::Bool(r12)).map_err(|e| rt::at_node(15, e))?;
            f.end_block(BlockId(2));
            f.charge()?;
            return Ok(None)
        }
        3 => {
            if !ALL { f.charge_n(6)?; }
            // Block 3, from node 22.
            // node 26: time
            if ALL { f.charge()?; }
            let r28: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(28), Value::Float(r28));
            }
            let r29: i64 = f.tick();
            if ALL {
                f.set(Reg(29), Value::Int(r29));
            }
            // node 27: time
            if ALL { f.charge()?; }
            let r30: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(30), Value::Float(r30));
            }
            let r31: i64 = f.tick();
            if ALL {
                f.set(Reg(31), Value::Int(r31));
            }
            // node 28: time
            if ALL { f.charge()?; }
            let r32: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(32), Value::Float(r32));
            }
            let r33: i64 = f.tick();
            if ALL {
                f.set(Reg(33), Value::Int(r33));
            }
            // node 25: Make Quat
            if ALL { f.charge()?; }
            let r27: Quat = rt::quat_make(0.5, r28 as f32, r30 as f32, r32 as f32);
            if ALL {
                f.set(Reg(27), Value::Quat(r27));
            }
            // node 24: Break Quat
            if ALL { f.charge()?; }
            let r23: f64 = f64::from(r27.x);
            if ALL {
                f.set(Reg(23), Value::Float(r23));
            }
            let r24: f64 = f64::from(r27.y);
            if ALL {
                f.set(Reg(24), Value::Float(r24));
            }
            let r25: f64 = f64::from(r27.z);
            if ALL {
                f.set(Reg(25), Value::Float(r25));
            }
            let r26: f64 = f64::from(r27.w);
            if ALL {
                f.set(Reg(26), Value::Float(r26));
            }
            // node 29: get "p.float"
            if ALL { f.charge()?; }
            let r34: f64 = rt::float_of(&f.host_value(4, PinType::Float).map_err(|e| rt::at_node(29, e))?);
            if ALL {
                f.set(Reg(34), Value::Float(r34));
            }
            if !ALL { f.charge_n(2)?; }
            // node 23: FloatMin
            if ALL { f.charge()?; }
            let r22: f64 = rt::float_min(r26, r34);
            if ALL {
                f.set(Reg(22), Value::Float(r22));
            }
            // node 22: set "p.float"
            if ALL { f.charge()?; }
            f.host_set(4, Value::Float(r22)).map_err(|e| rt::at_node(22, e))?;
            f.end_block(BlockId(3));
            f.charge()?;
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
