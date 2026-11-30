//! Graph `rand_016` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x4994b13001a86635`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_016`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_016", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x4994b13001a86635;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Int(2147483648),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.5),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::new(0.125, 0.0, 0.5, -1.0)))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .do_once(19, true)
        .host_items(&["probe::bump", "p.int", "p.vec4", "p.float"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(4)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, None, &[Reg(3)])
        .entry(5, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(6, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(7)
        .block(19)
        .block(19)
        .block(20)
        .block(24)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                if !ALL { f.charge_n(2)?; }
                // Block 0, from node 7.
                // node 10: time
                if ALL { f.charge()?; }
                let r7: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: i64 = f.tick();
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                // node 11: get "p.int"
                if ALL { f.charge()?; }
                let r9: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                if !ALL { f.charge_n(5)?; }
                // node 9: IntMul
                if ALL { f.charge()?; }
                let r6: i64 = i64::wrapping_mul(r8, r9);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 8: IntDiv
                if ALL { f.charge()?; }
                let r5: i64 = rt::int_div(2147483648, r6);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 14: time
                if ALL { f.charge()?; }
                let r12: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                let r13: i64 = f.tick();
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 16: time
                if ALL { f.charge()?; }
                let r15: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                let r16: i64 = f.tick();
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                // node 17: get "p.int"
                if ALL { f.charge()?; }
                let r17: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(17), Value::Int(r17));
                }
                if !ALL { f.charge_n(5)?; }
                // node 15: IntSub
                if ALL { f.charge()?; }
                let r14: i64 = i64::wrapping_sub(r16, r17);
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                // node 13: IntDiv
                if ALL { f.charge()?; }
                let r11: i64 = rt::int_div(r13, r14);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 18: time
                if ALL { f.charge()?; }
                let r18: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(18), Value::Float(r18));
                }
                let r19: i64 = f.tick();
                if ALL {
                    f.set(Reg(19), Value::Int(r19));
                }
                // node 12: IntMul
                if ALL { f.charge()?; }
                let r10: i64 = i64::wrapping_mul(r11, r19);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 7: call "probe::bump", directly
                if ALL { f.charge()?; }
                let a0 = r5;
                let a1 = r10;
                let cx = f.direct_call();
                let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(7, rt::arg_failed("probe::bump", "by", e)))?;
                let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(7, rt::arg_failed("probe::bump", "tag", e)))?;
                let r4: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(0)), (1, BlockId(1))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 19.
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                match f.do_once(0, false, Some(BlockId(3)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 19.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.do_once(0, true, Some(BlockId(3)))? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                if !ALL { f.charge_n(2)?; }
                // Block 3, from node 20.
                // node 16: time
                if ALL { f.charge()?; }
                let r15: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                let r16: i64 = f.tick();
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                // node 17: get "p.int"
                if ALL { f.charge()?; }
                let r17: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(17), Value::Int(r17));
                }
                if !ALL { f.charge_n(4)?; }
                // node 15: IntSub
                if ALL { f.charge()?; }
                let r14: i64 = i64::wrapping_sub(r16, r17);
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                // node 21: Int to Float
                if ALL { f.charge()?; }
                let r33: f64 = rt::widen(r14);
                if ALL {
                    f.set(Reg(33), Value::Float(r33));
                }
                // node 10: time
                if ALL { f.charge()?; }
                let r7: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: i64 = f.tick();
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                // node 11: get "p.int"
                if ALL { f.charge()?; }
                let r9: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                if !ALL { f.charge_n(6)?; }
                // node 9: IntMul
                if ALL { f.charge()?; }
                let r6: i64 = i64::wrapping_mul(r8, r9);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 21: Int to Float
                if ALL { f.charge()?; }
                let r34: f64 = rt::widen(r6);
                if ALL {
                    f.set(Reg(34), Value::Float(r34));
                }
                // node 23: Break Quat
                if ALL { f.charge()?; }
                let r22: f64 = f64::from(Quat::IDENTITY.x);
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                let r23: f64 = f64::from(Quat::IDENTITY.y);
                if ALL {
                    f.set(Reg(23), Value::Float(r23));
                }
                let r24: f64 = f64::from(Quat::IDENTITY.z);
                if ALL {
                    f.set(Reg(24), Value::Float(r24));
                }
                let r25: f64 = f64::from(Quat::IDENTITY.w);
                if ALL {
                    f.set(Reg(25), Value::Float(r25));
                }
                // node 22: FloatAbs
                if ALL { f.charge()?; }
                let r21: f64 = f64::abs(r23);
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                // node 21: Make Vec4
                if ALL { f.charge()?; }
                let r20: Vec4 = Vec4::new(r33 as f32, r34 as f32, r21 as f32, r23 as f32);
                if ALL {
                    f.set(Reg(20), Value::Vec4(r20));
                }
                // node 20: set "p.vec4"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Vec4(r20)).map_err(|e| rt::at_node(20, e))?;
                f.end_block(BlockId(3));
                f.charge()?;
                return Ok(None)
            }
            4 => {
                // Block 4, from node 24.
                // node 28: get "p.vec4"
                f.charge()?;
                let r29: Vec4 = rt::vec4_of(&f.host_value(2, PinType::Vec4).map_err(|e| rt::at_node(28, e))?);
                if ALL {
                    f.set(Reg(29), Value::Vec4(r29));
                }
                if !ALL { f.charge_n(2)?; }
                // node 27: Vec4Scale
                if ALL { f.charge()?; }
                let r28: Vec4 = r29 * 0.5;
                if ALL {
                    f.set(Reg(28), Value::Vec4(r28));
                }
                // node 29: get "p.float"
                if ALL { f.charge()?; }
                let r30: f64 = rt::float_of(&f.host_value(3, PinType::Float).map_err(|e| rt::at_node(29, e))?);
                if ALL {
                    f.set(Reg(30), Value::Float(r30));
                }
                if !ALL { f.charge_n(2)?; }
                // node 26: Vec4Scale
                if ALL { f.charge()?; }
                let r27: Vec4 = r28 * r30 as f32;
                if ALL {
                    f.set(Reg(27), Value::Vec4(r27));
                }
                // node 30: get "p.vec4"
                if ALL { f.charge()?; }
                let r31: Vec4 = rt::vec4_of(&f.host_value(2, PinType::Vec4).map_err(|e| rt::at_node(30, e))?);
                if ALL {
                    f.set(Reg(31), Value::Vec4(r31));
                }
                if !ALL { f.charge_n(2)?; }
                // node 25: Vec4Sub
                if ALL { f.charge()?; }
                let r26: Vec4 = r27 - r31;
                if ALL {
                    f.set(Reg(26), Value::Vec4(r26));
                }
                // node 24: set "p.vec4"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Vec4(r26)).map_err(|e| rt::at_node(24, e))?;
                f.end_block(BlockId(4));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
