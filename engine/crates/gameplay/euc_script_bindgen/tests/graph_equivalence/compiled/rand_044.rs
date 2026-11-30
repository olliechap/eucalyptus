//! Graph `rand_044` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x70e3a20bcc43ec64`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_044`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_044", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x70e3a20bcc43ec64;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Int(0),
            Value::Bool(false),
            Value::Entity(None),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Transform(Transform::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Float(7.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::new(-1.0, 0.0, 0.0, 0.0)))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::new(2.0, 2.0, 2.0)))
        .host_items(&["fx.count", "p.entity", "probe::twice", "p.transform", "p.quat", "p.float", "fx.mix"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(3)), &[])
        .entry(3, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(4)), &[])
        .block(4)
        .block(5)
        .block(6)
        .block(9)
        .block(10)
        .block(14)
        .block(24)
        .block(25)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 4.
                f.end_block(BlockId(0));
                f.charge()?;
                match f.sequence_first(&[None, Some(BlockId(1)), Some(BlockId(2))]) { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 5.
                // node 5: call "fx.count"
                f.charge()?;
                let r0: i64 = rt::int_of(&f.host_call_value(0, &[], PinType::Int).map_err(|e| rt::at_node(5, e))?);
                f.set(Reg(0), Value::Int(r0));
                f.end_block(BlockId(1));
                f.charge()?;
                return Ok(None)
            }
            2 => {
                // Block 2, from node 6.
                // node 8: get "p.entity"
                f.charge()?;
                let r2: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(8, e))?);
                if ALL {
                    f.set(Reg(2), Value::Entity(r2));
                }
                if !ALL { f.charge_end(2, BlockId(2))?; }
                // node 7: EntityEq
                if ALL { f.charge()?; }
                let r1: bool = Value::Entity(r2) == Value::Entity(None);
                if ALL {
                    f.set(Reg(1), Value::Bool(r1));
                }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                if r1 { return Ok(None) } else { return Ok(None) }
            }
            3 => {
                // Block 3, from node 9.
                // node 9: call "probe::twice"
                f.charge()?;
                let r3: i64 = rt::int_of(&f.host_call_value(2, &[], PinType::Int).map_err(|e| rt::at_node(9, e))?);
                f.set(Reg(3), Value::Int(r3));
                f.end_block(BlockId(3));
                f.charge()?;
                BlockId(2)
            }
            4 => {
                if !ALL { f.charge_end(5, BlockId(4))?; }
                // Block 4, from node 10.
                // node 13: Int to Float
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let r24: f64 = f0_f;
                if ALL {
                    f.set(Reg(24), Value::Float(r24));
                }
                // node 13: FloatNeg
                if ALL { f.charge()?; }
                let r6: f64 = -r24;
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                // node 12: FloatNeg
                if ALL { f.charge()?; }
                let r5: f64 = -r6;
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                // node 11: Ne
                if ALL { f.charge()?; }
                let r4: bool = r5 != 7.0;
                if ALL {
                    f.set(Reg(4), Value::Bool(r4));
                }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                if r4 { BlockId(5) } else { BlockId(7) }
            }
            5 => {
                // Block 5, from node 14.
                // node 16: get "p.quat"
                f.charge()?;
                let r8: Quat = rt::quat_of(&f.host_value(4, PinType::Quat).map_err(|e| rt::at_node(16, e))?);
                if ALL {
                    f.set(Reg(8), Value::Quat(r8));
                }
                if !ALL { f.charge_n(6)?; }
                // node 19: time
                if ALL { f.charge()?; }
                let r11: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                let r12: i64 = f.tick();
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 20: time
                if ALL { f.charge()?; }
                let r13: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: i64 = f.tick();
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                // node 18: Int to Float
                if ALL { f.charge()?; }
                let r28: f64 = rt::widen(r14);
                if ALL {
                    f.set(Reg(28), Value::Float(r28));
                }
                // node 18: Make Quat
                if ALL { f.charge()?; }
                let r10: Quat = rt::quat_make(0.0, r11 as f32, r13 as f32, r28 as f32);
                if ALL {
                    f.set(Reg(10), Value::Quat(r10));
                }
                // node 21: Int to Float
                if ALL { f.charge()?; }
                let f3_f = f.float(Reg(3));
                let r29: f64 = f3_f;
                if ALL {
                    f.set(Reg(29), Value::Float(r29));
                }
                // node 22: get "p.float"
                if ALL { f.charge()?; }
                let r16: f64 = rt::float_of(&f.host_value(5, PinType::Float).map_err(|e| rt::at_node(22, e))?);
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                // node 23: get "p.float"
                f.charge()?;
                let r17: f64 = rt::float_of(&f.host_value(5, PinType::Float).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(17), Value::Float(r17));
                }
                if !ALL { f.charge_n(4)?; }
                // node 21: MakeVec3
                if ALL { f.charge()?; }
                let r15: Vec3 = Vec3::new(r29 as f32, r16 as f32, r17 as f32);
                if ALL {
                    f.set(Reg(15), Value::Vec3(r15));
                }
                // node 17: QuatRotate
                if ALL { f.charge()?; }
                let r9: Vec3 = r10.rotate(r15);
                if ALL {
                    f.set(Reg(9), Value::Vec3(r9));
                }
                // node 15: Make Transform
                if ALL { f.charge()?; }
                let r7: Transform = Transform { translation: Vec3::ZERO, rotation: r8, scale: r9 };
                if ALL {
                    f.set(Reg(7), Value::Transform(r7));
                }
                // node 14: set "p.transform"
                if ALL { f.charge()?; }
                f.host_set(3, Value::Transform(r7)).map_err(|e| rt::at_node(14, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 24.
                // node 24: call "fx.count"
                if ALL { f.charge()?; }
                let r18: i64 = rt::int_of(&f.host_call_value(0, &[], PinType::Int).map_err(|e| rt::at_node(24, e))?);
                if ALL {
                    f.set(Reg(18), Value::Int(r18));
                }
                f.end_block(BlockId(6));
                f.charge()?;
                return Ok(None)
            }
            7 => {
                if !ALL { f.charge_n(2)?; }
                // Block 7, from node 25.
                // node 26: time
                if ALL { f.charge()?; }
                let r20: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                let r21: i64 = f.tick();
                if ALL {
                    f.set(Reg(21), Value::Int(r21));
                }
                // node 27: get "p.float"
                if ALL { f.charge()?; }
                let r22: f64 = rt::float_of(&f.host_value(5, PinType::Float).map_err(|e| rt::at_node(27, e))?);
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                // node 25: call "fx.mix"
                f.charge()?;
                let r19: f64 = rt::float_of(&f.host_call_value(6, &[Value::Int(r21), Value::Float(r22)], PinType::Float).map_err(|e| rt::at_node(25, e))?);
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                f.end_block(BlockId(7));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
