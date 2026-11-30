//! Graph `rand_179` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xf2b13241df809e29`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_179`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_179", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xf2b13241df809e29;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Int(0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Vec3(Vec3::new(0.5, 1.0, 1.0)),
            Value::Float(0.0),
            Value::Transform(Transform { translation: Vec3::new(2.0, 10.0, 0.125), rotation: Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 }, scale: Vec3::new(2.0, 0.5, -1.0) }),
        ])
        .variable("v0", PinType::Vec2, Value::Vec2(Vec2::ZERO))
        .variable("v1", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(10.0, -3.25, 2.0), rotation: Quat::IDENTITY, scale: Vec3::new(-1.0, -1.0, 0.5) }))
        .variable("v2", PinType::Entity, Value::Entity(None))
        .gate(10, false)
        .gate(14, false)
        .host_items(&["fx.count", "fx.note", "p.vec2", "p.int", "p.bool"])
        .events(&["e2", "e1", "e0"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, Some(BlockId(12)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(16)), &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(20)), &[])
        .entry(6, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(7)
        .block(10)
        .block(10)
        .block(10)
        .block(10)
        .block(11)
        .block(12)
        .block(13)
        .block(14)
        .block(14)
        .block(14)
        .block(14)
        .block(15)
        .block(17)
        .block(18)
        .block(24)
        .block(25)
        .block(26)
        .block(28)
        .block(32)
        .block(33)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                if !ALL { f.charge_end(4, BlockId(0))?; }
                // Block 0, from node 7.
                // node 9: FloatAbs
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let r4: f64 = f64::abs(f0_f);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                // node 8: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r21: f64 = f1_f;
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                // node 8: Ne
                if ALL { f.charge()?; }
                let r3: bool = r4 != r21;
                if ALL {
                    f.set(Reg(3), Value::Bool(r3));
                }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                if r3 { BlockId(2) } else { BlockId(7) }
            }
            1 => {
                // Block 1, from node 10.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.gate(0, GateAction::Enter, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 10.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.gate(0, GateAction::Open, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 10.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.gate(0, GateAction::Close, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 10.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.gate(0, GateAction::Toggle, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 11.
                // node 11: emit "e2"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(11, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 12.
                // node 12: emit "e1"
                if ALL { f.charge()?; }
                f.emit(1).map_err(|e| rt::at_node(12, e))?;
                f.end_block(BlockId(6));
                f.charge()?;
                return Ok(None)
            }
            7 => {
                // Block 7, from node 13.
                // node 13: call "fx.count"
                f.charge()?;
                let r5: i64 = rt::int_of(&f.host_call_value(0, &[], PinType::Int).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(7)), (1, BlockId(9))])?; }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 9, from node 14.
                f.end_block(BlockId(9));
                if ALL { f.charge()?; }
                match f.gate(1, GateAction::Open, None)? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 14.
                f.end_block(BlockId(8));
                f.charge()?;
                match f.gate(1, GateAction::Enter, None)? { Some(next) => next, None => return Ok(None) }
            }
            10 => {
                // Block 10, from node 14.
                f.end_block(BlockId(10));
                f.charge()?;
                match f.gate(1, GateAction::Close, None)? { Some(next) => next, None => return Ok(None) }
            }
            11 => {
                // Block 11, from node 14.
                f.end_block(BlockId(11));
                f.charge()?;
                match f.gate(1, GateAction::Toggle, None)? { Some(next) => next, None => return Ok(None) }
            }
            12 => {
                if !ALL { f.charge_n(2)?; }
                // Block 12, from node 15.
                // node 16: variable "v2"
                if ALL { f.charge()?; }
                let r6: Option<Entity> = f.var_as(2, rt::entity_of).map_err(|e| rt::at_node(16, e))?;
                if ALL {
                    f.set(Reg(6), Value::Entity(r6));
                }
                // node 15: call "fx.note"
                if ALL { f.charge()?; }
                f.host_call(1, &[Value::Entity(r6), Value::Vec3(Vec3::new(0.5, 1.0, 1.0))], None).map_err(|e| rt::at_node(15, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(12))])?; }
                f.end_block(BlockId(12));
                if ALL { f.charge()?; }
                // Block 13, from node 17.
                // node 17: call "fx.count"
                if ALL { f.charge()?; }
                let r7: i64 = rt::int_of(&f.host_call_value(0, &[], PinType::Int).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(13))])?; }
                f.end_block(BlockId(13));
                if ALL { f.charge()?; }
                // Block 14, from node 18.
                // node 22: get "p.vec2"
                if ALL { f.charge()?; }
                let r11: Vec2 = rt::vec2_of(&f.host_value(2, PinType::Vec2).map_err(|e| rt::at_node(22, e))?);
                if ALL {
                    f.set(Reg(11), Value::Vec2(r11));
                }
                // node 23: get "p.int"
                f.charge()?;
                let r12: i64 = rt::int_of(&f.host_value(3, PinType::Int).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                if !ALL { f.charge_n(5)?; }
                // node 21: Int to Float
                if ALL { f.charge()?; }
                let r23: f64 = rt::widen(r12);
                if ALL {
                    f.set(Reg(23), Value::Float(r23));
                }
                // node 21: Vec2Scale
                if ALL { f.charge()?; }
                let r10: Vec2 = r11 * r23 as f32;
                if ALL {
                    f.set(Reg(10), Value::Vec2(r10));
                }
                // node 20: Vec2Sub
                if ALL { f.charge()?; }
                let r9: Vec2 = r10 - r10;
                if ALL {
                    f.set(Reg(9), Value::Vec2(r9));
                }
                // node 19: Vec2Scale
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let r8: Vec2 = r9 * f0_f as f32;
                if ALL {
                    f.set(Reg(8), Value::Vec2(r8));
                }
                // node 18: set "p.vec2"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Vec2(r8)).map_err(|e| rt::at_node(18, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(14))])?; }
                f.end_block(BlockId(14));
                if ALL { f.charge()?; }
                // Block 15, from node 24.
                // node 24: emit "e2"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(24, e))?;
                f.end_block(BlockId(15));
                f.charge()?;
                return Ok(None)
            }
            16 => {
                // Block 16, from node 25.
                // node 25: call "fx.count"
                f.charge()?;
                let r13: i64 = rt::int_of(&f.host_call_value(0, &[], PinType::Int).map_err(|e| rt::at_node(25, e))?);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(16))])?; }
                f.end_block(BlockId(16));
                if ALL { f.charge()?; }
                // Block 17, from node 26.
                // node 27: get "p.vec2"
                if ALL { f.charge()?; }
                let r15: Vec2 = rt::vec2_of(&f.host_value(2, PinType::Vec2).map_err(|e| rt::at_node(27, e))?);
                if ALL {
                    f.set(Reg(15), Value::Vec2(r15));
                }
                // node 26: set variable "v0"
                f.charge()?;
                f.store_var(0, Value::Vec2(r15)).map_err(|e| rt::at_node(26, e))?;
                if !ALL { f.charge_over(6, &[(1, BlockId(17))])?; }
                // node 26: Copy
                if ALL { f.charge()?; }
                let r14: Vec2 = r15;
                if ALL {
                    f.set(Reg(14), Value::Vec2(r14));
                }
                f.end_block(BlockId(17));
                if ALL { f.charge()?; }
                // Block 18, from node 28.
                // node 31: variable "v1"
                if ALL { f.charge()?; }
                let r19: Transform = f.var_as(1, rt::transform_of).map_err(|e| rt::at_node(31, e))?;
                if ALL {
                    f.set(Reg(19), Value::Transform(r19));
                }
                // node 30: TransformInverse
                if ALL { f.charge()?; }
                let r18: Transform = r19.inverse();
                if ALL {
                    f.set(Reg(18), Value::Transform(r18));
                }
                // node 29: TransformMul
                if ALL { f.charge()?; }
                let r17: Transform = Transform { translation: Vec3::new(2.0, 10.0, 0.125), rotation: Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 }, scale: Vec3::new(2.0, 0.5, -1.0) }.mul_transform(&r18);
                if ALL {
                    f.set(Reg(17), Value::Transform(r17));
                }
                // node 28: set variable "v1"
                if ALL { f.charge()?; }
                f.store_var(1, Value::Transform(r17)).map_err(|e| rt::at_node(28, e))?;
                if !ALL { f.charge_over(3, &[(1, BlockId(18))])?; }
                // node 28: Copy
                if ALL { f.charge()?; }
                let r16: Transform = r17;
                if ALL {
                    f.set(Reg(16), Value::Transform(r16));
                }
                f.end_block(BlockId(18));
                if ALL { f.charge()?; }
                // Block 19, from node 32.
                // node 32: emit "e0"
                if ALL { f.charge()?; }
                f.emit(2).map_err(|e| rt::at_node(32, e))?;
                f.end_block(BlockId(19));
                f.charge()?;
                return Ok(None)
            }
            20 => {
                // Block 20, from node 33.
                // node 34: get "p.bool"
                f.charge()?;
                let r20: bool = rt::bool_of(&f.host_value(4, PinType::Bool).map_err(|e| rt::at_node(34, e))?);
                if ALL {
                    f.set(Reg(20), Value::Bool(r20));
                }
                f.end_block(BlockId(20));
                f.charge()?;
                if r20 { return Ok(None) } else { return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
