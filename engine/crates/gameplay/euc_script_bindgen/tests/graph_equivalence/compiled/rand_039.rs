//! Graph `rand_039` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x96e84cda6e5a0349`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_039`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_039", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x96e84cda6e5a0349;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Int(0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Entity(None),
        ])
        .variable("v0", PinType::Vec2, Value::Vec2(Vec2::new(1.0, 1.0)))
        .variable("v1", PinType::Vec4, Value::Vec4(Vec4::new(-3.25, 1.0, 0.5, 0.125)))
        .host_items(&["fx.mix", "probe::id", "p.int", "p.bool", "probe::bump", "p.float", "probe::twice", "p.vec4"])
        .events(&["e0", "e2"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .block(5)
        .block(13)
        .block(14)
        .block(23)
        .block(24)
        .block(25)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 5.
            // node 9: get "p.int"
            f.charge()?;
            let r7: i64 = rt::int_of(&f.host_value(2, PinType::Int).map_err(|e| rt::at_node(9, e))?);
            if ALL {
                f.set(Reg(7), Value::Int(r7));
            }
            // node 10: get "p.bool"
            f.charge()?;
            let r8: bool = rt::bool_of(&f.host_value(3, PinType::Bool).map_err(|e| rt::at_node(10, e))?);
            if ALL {
                f.set(Reg(8), Value::Bool(r8));
            }
            // node 8: call "probe::id", directly
            f.charge()?;
            let a0 = r7;
            let a1 = r8;
            f.direct_call();
            let r6: i64 = crate::probe::api::id(a0, a1);
            if ALL {
                f.set(Reg(6), Value::Int(r6));
            }
            // node 11: get "p.int"
            f.charge()?;
            let r9: i64 = rt::int_of(&f.host_value(2, PinType::Int).map_err(|e| rt::at_node(11, e))?);
            if ALL {
                f.set(Reg(9), Value::Int(r9));
            }
            if !ALL { f.charge_n(2)?; }
            // node 7: IntMin
            if ALL { f.charge()?; }
            let r5: i64 = i64::min(r6, r9);
            if ALL {
                f.set(Reg(5), Value::Int(r5));
            }
            // node 12: get "p.int"
            if ALL { f.charge()?; }
            let r10: i64 = rt::int_of(&f.host_value(2, PinType::Int).map_err(|e| rt::at_node(12, e))?);
            if ALL {
                f.set(Reg(10), Value::Int(r10));
            }
            if !ALL { f.charge_n(3)?; }
            // node 6: IntSub
            if ALL { f.charge()?; }
            let r4: i64 = i64::wrapping_sub(r5, r10);
            if ALL {
                f.set(Reg(4), Value::Int(r4));
            }
            // node 5: Int to Float
            if ALL { f.charge()?; }
            let r30: f64 = rt::widen(r7);
            if ALL {
                f.set(Reg(30), Value::Float(r30));
            }
            // node 5: call "fx.mix"
            if ALL { f.charge()?; }
            let r3: f64 = rt::float_of(&f.host_call_value(0, &[Value::Int(r4), Value::Float(r30)], PinType::Float).map_err(|e| rt::at_node(5, e))?);
            if ALL {
                f.set(Reg(3), Value::Float(r3));
            }
            if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 13.
            // node 13: emit "e0"
            if ALL { f.charge()?; }
            f.emit(0).map_err(|e| rt::at_node(13, e))?;
            if !ALL { f.charge_over(3, &[(0, BlockId(1))])?; }
            f.end_block(BlockId(1));
            if ALL { f.charge()?; }
            // Block 2, from node 14.
            // node 16: time
            if ALL { f.charge()?; }
            let r13: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(13), Value::Float(r13));
            }
            let r14: i64 = f.tick();
            if ALL {
                f.set(Reg(14), Value::Int(r14));
            }
            // node 19: get "p.float"
            if ALL { f.charge()?; }
            let r17: f64 = rt::float_of(&f.host_value(5, PinType::Float).map_err(|e| rt::at_node(19, e))?);
            if ALL {
                f.set(Reg(17), Value::Float(r17));
            }
            if !ALL { f.charge_n(2)?; }
            // node 18: FloatFloor
            if ALL { f.charge()?; }
            let r16: i64 = rt::floor_to_int(r17);
            if ALL {
                f.set(Reg(16), Value::Int(r16));
            }
            // node 10: get "p.bool"
            if ALL { f.charge()?; }
            let r8: bool = rt::bool_of(&f.host_value(3, PinType::Bool).map_err(|e| rt::at_node(10, e))?);
            if ALL {
                f.set(Reg(8), Value::Bool(r8));
            }
            // node 17: call "probe::id", directly
            f.charge()?;
            let a0 = r16;
            let a1 = r8;
            f.direct_call();
            let r15: i64 = crate::probe::api::id(a0, a1);
            if ALL {
                f.set(Reg(15), Value::Int(r15));
            }
            if !ALL { f.charge_n(2)?; }
            // node 15: IntDiv
            if ALL { f.charge()?; }
            let r12: i64 = rt::int_div(r14, r15);
            if ALL {
                f.set(Reg(12), Value::Int(r12));
            }
            // node 11: get "p.int"
            if ALL { f.charge()?; }
            let r9: i64 = rt::int_of(&f.host_value(2, PinType::Int).map_err(|e| rt::at_node(11, e))?);
            if ALL {
                f.set(Reg(9), Value::Int(r9));
            }
            // node 9: get "p.int"
            f.charge()?;
            let r7: i64 = rt::int_of(&f.host_value(2, PinType::Int).map_err(|e| rt::at_node(9, e))?);
            if ALL {
                f.set(Reg(7), Value::Int(r7));
            }
            // node 8: call "probe::id", directly
            f.charge()?;
            let a0 = r7;
            let a1 = r8;
            f.direct_call();
            let r6: i64 = crate::probe::api::id(a0, a1);
            if ALL {
                f.set(Reg(6), Value::Int(r6));
            }
            if !ALL { f.charge_n(2)?; }
            // node 7: IntMin
            if ALL { f.charge()?; }
            let r5: i64 = i64::min(r6, r9);
            if ALL {
                f.set(Reg(5), Value::Int(r5));
            }
            // node 12: get "p.int"
            if ALL { f.charge()?; }
            let r10: i64 = rt::int_of(&f.host_value(2, PinType::Int).map_err(|e| rt::at_node(12, e))?);
            if ALL {
                f.set(Reg(10), Value::Int(r10));
            }
            if !ALL { f.charge_n(4)?; }
            // node 6: IntSub
            if ALL { f.charge()?; }
            let r4: i64 = i64::wrapping_sub(r5, r10);
            if ALL {
                f.set(Reg(4), Value::Int(r4));
            }
            // node 21: IntMin
            if ALL { f.charge()?; }
            let r19: i64 = i64::min(r9, r4);
            if ALL {
                f.set(Reg(19), Value::Int(r19));
            }
            // node 22: EntityEq
            if ALL { f.charge()?; }
            let f2_v = f.get(Reg(2));
            let r20: bool = f2_v == Value::Entity(None);
            if ALL {
                f.set(Reg(20), Value::Bool(r20));
            }
            // node 20: call "probe::id", directly
            if ALL { f.charge()?; }
            let a0 = r19;
            let a1 = r20;
            f.direct_call();
            let r18: i64 = crate::probe::api::id(a0, a1);
            if ALL {
                f.set(Reg(18), Value::Int(r18));
            }
            // node 14: call "probe::bump", directly
            f.charge()?;
            let a0 = r12;
            let a1 = r18;
            let cx = f.direct_call();
            let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(14, rt::arg_failed("probe::bump", "by", e)))?;
            let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(14, rt::arg_failed("probe::bump", "tag", e)))?;
            let r11: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
            if ALL {
                f.set(Reg(11), Value::Int(r11));
            }
            if !ALL { f.charge_over(2, &[(0, BlockId(2))])?; }
            f.end_block(BlockId(2));
            if ALL { f.charge()?; }
            // Block 3, from node 23.
            // node 23: emit "e2"
            if ALL { f.charge()?; }
            f.emit(1).map_err(|e| rt::at_node(23, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(3))])?; }
            f.end_block(BlockId(3));
            if ALL { f.charge()?; }
            // Block 4, from node 24.
            // node 24: call "probe::twice"
            if ALL { f.charge()?; }
            let r21: i64 = rt::int_of(&f.host_call_value(6, &[], PinType::Int).map_err(|e| rt::at_node(24, e))?);
            if ALL {
                f.set(Reg(21), Value::Int(r21));
            }
            if !ALL { f.charge_over(3, &[(0, BlockId(4))])?; }
            f.end_block(BlockId(4));
            if ALL { f.charge()?; }
            // Block 5, from node 25.
            // node 29: variable "v1"
            if ALL { f.charge()?; }
            let r26: Vec4 = f.var_as(1, rt::vec4_of).map_err(|e| rt::at_node(29, e))?;
            if ALL {
                f.set(Reg(26), Value::Vec4(r26));
            }
            // node 30: get "p.vec4"
            if ALL { f.charge()?; }
            let r27: Vec4 = rt::vec4_of(&f.host_value(7, PinType::Vec4).map_err(|e| rt::at_node(30, e))?);
            if ALL {
                f.set(Reg(27), Value::Vec4(r27));
            }
            if !ALL { f.charge_n(2)?; }
            // node 28: Vec4Add
            if ALL { f.charge()?; }
            let r25: Vec4 = r26 + r27;
            if ALL {
                f.set(Reg(25), Value::Vec4(r25));
            }
            // node 31: get "p.vec4"
            if ALL { f.charge()?; }
            let r28: Vec4 = rt::vec4_of(&f.host_value(7, PinType::Vec4).map_err(|e| rt::at_node(31, e))?);
            if ALL {
                f.set(Reg(28), Value::Vec4(r28));
            }
            if !ALL { f.charge_n(2)?; }
            // node 27: Vec4Sub
            if ALL { f.charge()?; }
            let r24: Vec4 = r25 - r28;
            if ALL {
                f.set(Reg(24), Value::Vec4(r24));
            }
            // node 32: get "p.float"
            if ALL { f.charge()?; }
            let r29: f64 = rt::float_of(&f.host_value(5, PinType::Float).map_err(|e| rt::at_node(32, e))?);
            if ALL {
                f.set(Reg(29), Value::Float(r29));
            }
            if !ALL { f.charge_n(2)?; }
            // node 26: Vec4Scale
            if ALL { f.charge()?; }
            let r23: Vec4 = r24 * r29 as f32;
            if ALL {
                f.set(Reg(23), Value::Vec4(r23));
            }
            // node 25: set variable "v1"
            if ALL { f.charge()?; }
            f.store_var(1, Value::Vec4(r23)).map_err(|e| rt::at_node(25, e))?;
            if !ALL { f.charge_end(2, BlockId(5))?; }
            // node 25: Copy
            if ALL { f.charge()?; }
            let r22: Vec4 = r23;
            if ALL {
                f.set(Reg(22), Value::Vec4(r22));
            }
            f.end_block(BlockId(5));
            if ALL { f.charge()?; }
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
