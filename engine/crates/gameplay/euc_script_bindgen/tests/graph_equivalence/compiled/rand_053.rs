//! Graph `rand_053` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x00a0b6b5fcabfae5`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_053`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_053", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x00a0b6b5fcabfae5;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(2),
            Value::Int(9223372036854775807),
            Value::Float(-0.0),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::new(10.0, 0.0, -1.0, 0.0)))
        .variable("v1", PinType::Entity, Value::Entity(None))
        .gate(11, false)
        .gate(12, true)
        .gate(13, true)
        .gate(14, false)
        .host_items(&["fx.fail", "probe::id", "p.bool", "fx.count", "p.vec3", "probe::weigh"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(11)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(6)
        .block(11)
        .block(11)
        .block(11)
        .block(11)
        .block(12)
        .block(12)
        .block(12)
        .block(12)
        .block(13)
        .block(13)
        .block(13)
        .block(13)
        .block(14)
        .block(14)
        .block(14)
        .block(14)
        .block(15)
        .block(16)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::weigh".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 6.
                // node 10: get "p.bool"
                f.charge()?;
                let r6: bool = rt::bool_of(&f.host_value(2, PinType::Bool).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(6), Value::Bool(r6));
                }
                // node 9: call "probe::id", directly
                f.charge()?;
                let f1_i = f.int(Reg(1));
                let a0 = f1_i;
                let a1 = r6;
                f.direct_call();
                let r5: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                if !ALL { f.charge_n(3)?; }
                // node 8: IntRem
                if ALL { f.charge()?; }
                let r4: i64 = rt::int_rem(r5, 2);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                // node 7: IntMul
                if ALL { f.charge()?; }
                let r3: i64 = i64::wrapping_mul(r4, 9223372036854775807);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                // node 6: call "fx.fail"
                if ALL { f.charge()?; }
                let r2: i64 = rt::int_of(&f.host_call_value(0, &[Value::Int(r3)], PinType::Int).map_err(|e| rt::at_node(6, e))?);
                if ALL {
                    f.set(Reg(2), Value::Int(r2));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(0)), (1, BlockId(4))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 4, from node 11.
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                match f.gate(0, GateAction::Toggle, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 11.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.gate(0, GateAction::Enter, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 11.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.gate(0, GateAction::Open, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 11.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.gate(0, GateAction::Close, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 12.
                f.end_block(BlockId(5));
                f.charge()?;
                match f.gate(1, GateAction::Enter, None)? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 12.
                f.end_block(BlockId(6));
                f.charge()?;
                match f.gate(1, GateAction::Open, None)? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 12.
                f.end_block(BlockId(7));
                f.charge()?;
                match f.gate(1, GateAction::Close, None)? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 12.
                f.end_block(BlockId(8));
                f.charge()?;
                match f.gate(1, GateAction::Toggle, None)? { Some(next) => next, None => return Ok(None) }
            }
            9 => {
                // Block 9, from node 13.
                f.end_block(BlockId(9));
                f.charge()?;
                match f.gate(2, GateAction::Enter, Some(BlockId(16)))? { Some(next) => next, None => return Ok(None) }
            }
            10 => {
                // Block 10, from node 13.
                f.end_block(BlockId(10));
                f.charge()?;
                match f.gate(2, GateAction::Open, Some(BlockId(16)))? { Some(next) => next, None => return Ok(None) }
            }
            11 => {
                // Block 11, from node 13.
                f.end_block(BlockId(11));
                f.charge()?;
                match f.gate(2, GateAction::Close, Some(BlockId(16)))? { Some(next) => next, None => return Ok(None) }
            }
            12 => {
                // Block 12, from node 13.
                f.end_block(BlockId(12));
                f.charge()?;
                match f.gate(2, GateAction::Toggle, Some(BlockId(16)))? { Some(next) => next, None => return Ok(None) }
            }
            13 => {
                // Block 13, from node 14.
                f.end_block(BlockId(13));
                f.charge()?;
                match f.gate(3, GateAction::Enter, Some(BlockId(17)))? { Some(next) => next, None => return Ok(None) }
            }
            14 => {
                // Block 14, from node 14.
                f.end_block(BlockId(14));
                f.charge()?;
                match f.gate(3, GateAction::Open, Some(BlockId(17)))? { Some(next) => next, None => return Ok(None) }
            }
            15 => {
                // Block 15, from node 14.
                f.end_block(BlockId(15));
                f.charge()?;
                match f.gate(3, GateAction::Close, Some(BlockId(17)))? { Some(next) => next, None => return Ok(None) }
            }
            16 => {
                // Block 16, from node 14.
                f.end_block(BlockId(16));
                f.charge()?;
                match f.gate(3, GateAction::Toggle, Some(BlockId(17)))? { Some(next) => next, None => return Ok(None) }
            }
            17 => {
                // Block 17, from node 15.
                // node 15: call "fx.count"
                f.charge()?;
                let r7: i64 = rt::int_of(&f.host_call_value(3, &[], PinType::Int).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(17))])?; }
                f.end_block(BlockId(17));
                if ALL { f.charge()?; }
                // Block 18, from node 16.
                // node 20: get "p.vec3"
                if ALL { f.charge()?; }
                let r14: Vec3 = rt::vec3_of(&f.host_value(4, PinType::Vec3).map_err(|e| rt::at_node(20, e))?);
                if ALL {
                    f.set(Reg(14), Value::Vec3(r14));
                }
                if !ALL { f.charge_n(5)?; }
                // node 19: QuatFromAxisAngle
                if ALL { f.charge()?; }
                let r13: Quat = rt::quat_from_axis_angle(r14, -0.0);
                if ALL {
                    f.set(Reg(13), Value::Quat(r13));
                }
                // node 18: Break Quat
                if ALL { f.charge()?; }
                let r9: f64 = f64::from(r13.x);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                let r10: f64 = f64::from(r13.y);
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: f64 = f64::from(r13.z);
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                let r12: f64 = f64::from(r13.w);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                // node 22: time
                if ALL { f.charge()?; }
                let r16: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                let r17: i64 = f.tick();
                if ALL {
                    f.set(Reg(17), Value::Int(r17));
                }
                // node 23: time
                if ALL { f.charge()?; }
                let r18: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(18), Value::Float(r18));
                }
                let r19: i64 = f.tick();
                if ALL {
                    f.set(Reg(19), Value::Int(r19));
                }
                // node 21: call "probe::weigh", directly
                if ALL { f.charge()?; }
                let a0 = r16;
                let a1 = r19;
                let cx = f.direct_call();
                let a1 = rt::arg_u32(a1).map_err(|e| rt::at_node(21, rt::arg_failed("probe::weigh", "y", e)))?;
                let r15: f64 = crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx));
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                if !ALL { f.charge_n(2)?; }
                // node 17: Ne
                if ALL { f.charge()?; }
                let r8: bool = r12 != r15;
                if ALL {
                    f.set(Reg(8), Value::Bool(r8));
                }
                // node 16: set "p.bool"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Bool(r8)).map_err(|e| rt::at_node(16, e))?;
                f.end_block(BlockId(18));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
