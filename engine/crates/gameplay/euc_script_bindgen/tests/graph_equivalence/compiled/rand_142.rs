//! Graph `rand_142` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xfe25e6aba548a774`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_142`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_142", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xfe25e6aba548a774;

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
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Vec4(Vec4::new(1.0, -3.25, -1.0, 1.0)),
            Value::Int(i64::MIN),
            Value::Int(300),
            Value::Float(0.0),
            Value::Transform(Transform { translation: Vec3::new(0.0, -3.25, 10.0), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(-1.0, 2.0, -1.0) }),
            Value::Transform(Transform::IDENTITY),
            Value::Float(-3.75),
        ])
        .variable("v0", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .variable("v1", PinType::Vec2, Value::Vec2(Vec2::new(1.0, -3.25)))
        .gate(6, true)
        .do_once(8, true)
        .delay(9)
        .do_once(14, false)
        .host_items(&["p.vec4", "fx.count", "p.transform", "p.quat", "p.float"])
        .events(&["e1", "e2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(6)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(15)), &[])
        .block(4)
        .block(5)
        .block(6)
        .block(6)
        .block(6)
        .block(6)
        .block(7)
        .block(8)
        .block(8)
        .delay_block(9, 2, None)
        .block(13)
        .block(14)
        .block(14)
        .block(15)
        .block(16)
        .block(18)
        .block(20)
        .block(21)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 4.
                // node 4: emit "e1"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(4, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 5.
                // node 5: set "p.vec4"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Vec4(Vec4::new(1.0, -3.25, -1.0, 1.0))).map_err(|e| rt::at_node(5, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1)), (1, BlockId(5))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 5, from node 6.
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                match f.gate(0, GateAction::Toggle, None)? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 6.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.gate(0, GateAction::Enter, None)? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 6.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.gate(0, GateAction::Open, None)? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 6.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.gate(0, GateAction::Close, None)? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 7.
                f.end_block(BlockId(6));
                f.charge()?;
                match f.sequence_first(&[Some(BlockId(7)), Some(BlockId(10)), Some(BlockId(13))]) { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 8.
                f.end_block(BlockId(7));
                f.charge()?;
                match f.do_once(1, false, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 8.
                f.end_block(BlockId(8));
                f.charge()?;
                match f.do_once(1, true, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            9 => {
                if !ALL { f.charge_end(5, BlockId(9))?; }
                // Block 9, from node 9.
                // node 12: IntMax
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r4: i64 = i64::max(f1_i, 300);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                // node 11: Int to Float
                if ALL { f.charge()?; }
                let r18: f64 = rt::widen(r4);
                if ALL {
                    f.set(Reg(18), Value::Float(r18));
                }
                // node 11: FloatFloor
                if ALL { f.charge()?; }
                let r3: i64 = rt::floor_to_int(r18);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                // node 10: IntRem
                if ALL { f.charge()?; }
                let r2: i64 = rt::int_rem(i64::MIN, r3);
                if ALL {
                    f.set(Reg(2), Value::Int(r2));
                }
                f.end_block(BlockId(9));
                if ALL { f.charge()?; }
                match f.delay(2, r2, None)? { Some(next) => next, None => return Ok(None) }
            }
            10 => {
                // Block 10, from node 13.
                // node 13: emit "e2"
                f.charge()?;
                f.emit(1).map_err(|e| rt::at_node(13, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(10)), (1, BlockId(11))])?; }
                f.end_block(BlockId(10));
                if ALL { f.charge()?; }
                // Block 11, from node 14.
                f.end_block(BlockId(11));
                if ALL { f.charge()?; }
                match f.do_once(3, false, None)? { Some(next) => next, None => return Ok(None) }
            }
            12 => {
                // Block 12, from node 14.
                f.end_block(BlockId(12));
                f.charge()?;
                match f.do_once(3, true, None)? { Some(next) => next, None => return Ok(None) }
            }
            13 => {
                // Block 13, from node 15.
                // node 15: call "fx.count"
                f.charge()?;
                let r5: i64 = rt::int_of(&f.host_call_value(1, &[], PinType::Int).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                if !ALL { f.charge_over(3, &[(0, BlockId(13))])?; }
                f.end_block(BlockId(13));
                if ALL { f.charge()?; }
                // Block 14, from node 16.
                // node 17: TransformInverse
                if ALL { f.charge()?; }
                let r6: Transform = Transform { translation: Vec3::new(0.0, -3.25, 10.0), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(-1.0, 2.0, -1.0) }.inverse();
                if ALL {
                    f.set(Reg(6), Value::Transform(r6));
                }
                // node 16: set "p.transform"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Transform(r6)).map_err(|e| rt::at_node(16, e))?;
                f.end_block(BlockId(14));
                f.charge()?;
                return Ok(None)
            }
            15 => {
                if !ALL { f.charge_n(2)?; }
                // Block 15, from node 18.
                // node 19: Break Transform
                if ALL { f.charge()?; }
                let r7: Vec3 = Transform::IDENTITY.translation;
                if ALL {
                    f.set(Reg(7), Value::Vec3(r7));
                }
                let r8: Quat = Transform::IDENTITY.rotation;
                if ALL {
                    f.set(Reg(8), Value::Quat(r8));
                }
                let r9: Vec3 = Transform::IDENTITY.scale;
                if ALL {
                    f.set(Reg(9), Value::Vec3(r9));
                }
                // node 18: set "p.quat"
                if ALL { f.charge()?; }
                f.host_set(3, Value::Quat(r8)).map_err(|e| rt::at_node(18, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(15)), (1, BlockId(16))])?; }
                f.end_block(BlockId(15));
                if ALL { f.charge()?; }
                // Block 16, from node 20.
                f.end_block(BlockId(16));
                if ALL { f.charge()?; }
                match f.sequence_first(&[Some(BlockId(17)), None]) { Some(next) => next, None => return Ok(None) }
            }
            17 => {
                // Block 17, from node 21.
                // node 25: get "p.vec4"
                f.charge()?;
                let r13: Vec4 = rt::vec4_of(&f.host_value(0, PinType::Vec4).map_err(|e| rt::at_node(25, e))?);
                if ALL {
                    f.set(Reg(13), Value::Vec4(r13));
                }
                if !ALL { f.charge_n(3)?; }
                // node 24: Vec4Length
                if ALL { f.charge()?; }
                let r12: f64 = f64::from(r13.length());
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                // node 23: FloatLerp
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let r11: f64 = rt::float_lerp(r12, f0_f, -3.75);
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                // node 26: get "p.float"
                if ALL { f.charge()?; }
                let r14: f64 = rt::float_of(&f.host_value(4, PinType::Float).map_err(|e| rt::at_node(26, e))?);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                if !ALL { f.charge_end(2, BlockId(17))?; }
                // node 22: Lt
                if ALL { f.charge()?; }
                let r10: bool = r11 < r14;
                if ALL {
                    f.set(Reg(10), Value::Bool(r10));
                }
                f.end_block(BlockId(17));
                if ALL { f.charge()?; }
                if r10 { return Ok(None) } else { return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
