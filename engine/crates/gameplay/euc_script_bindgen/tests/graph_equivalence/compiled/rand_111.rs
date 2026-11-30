//! Graph `rand_111` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xa8575e2cb4600efe`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_111`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_111", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xa8575e2cb4600efe;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Transform(Transform::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Vec3(Vec3::new(0.125, 10.0, -3.25)),
            Value::Int(0),
            Value::Int(0),
            Value::Int(5),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Int, Value::Int(i64::MIN))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::new(-3.25, -1.0, -3.25)))
        .variable("v2", PinType::Vec2, Value::Vec2(Vec2::new(0.5, 0.5)))
        .delay(12)
        .host_items(&["p.transform", "fx.fail", "p.bool", "p.int", "p.vec3", "p.float"])
        .events(&["e0", "e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(9)), &[])
        .block(4)
        .block(10)
        .block(11)
        .delay_block(12, 0, Some(BlockId(4)))
        .block(18)
        .block(20)
        .block(22)
        .block(23)
        .block(24)
        .block(26)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                if !ALL { f.charge_n(6)?; }
                // Block 0, from node 4.
                // node 8: variable "v1"
                if ALL { f.charge()?; }
                let r5: Vec3 = f.var_as(1, rt::vec3_of).map_err(|e| rt::at_node(8, e))?;
                if ALL {
                    f.set(Reg(5), Value::Vec3(r5));
                }
                // node 9: variable "v1"
                if ALL { f.charge()?; }
                let r6: Vec3 = f.var_as(1, rt::vec3_of).map_err(|e| rt::at_node(9, e))?;
                if ALL {
                    f.set(Reg(6), Value::Vec3(r6));
                }
                // node 7: Vec3Add
                if ALL { f.charge()?; }
                let r4: Vec3 = r5 + r6;
                if ALL {
                    f.set(Reg(4), Value::Vec3(r4));
                }
                // node 6: QuatFromAxisAngle
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let r3: Quat = rt::quat_from_axis_angle(r4, f0_f as f32);
                if ALL {
                    f.set(Reg(3), Value::Quat(r3));
                }
                // node 5: Make Transform
                if ALL { f.charge()?; }
                let r2: Transform = Transform { translation: Vec3::new(0.125, 10.0, -3.25), rotation: r3, scale: r6 };
                if ALL {
                    f.set(Reg(2), Value::Transform(r2));
                }
                // node 4: set "p.transform"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Transform(r2)).map_err(|e| rt::at_node(4, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 10.
                // node 10: emit "e0"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(10, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 11.
                // node 11: call "fx.fail"
                if ALL { f.charge()?; }
                let r7: i64 = rt::int_of(&f.host_call_value(1, &[Value::Int(0)], PinType::Int).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                if !ALL { f.charge_end(6, BlockId(3))?; }
                // Block 3, from node 12.
                // node 16: time
                if ALL { f.charge()?; }
                let r11: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                let r12: i64 = f.tick();
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 15: FloatRound
                if ALL { f.charge()?; }
                let r10: i64 = rt::round_to_int(r11);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 14: IntMul
                if ALL { f.charge()?; }
                let r9: i64 = i64::wrapping_mul(r10, 0);
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                // node 17: IntAdd
                if ALL { f.charge()?; }
                let r13: i64 = i64::wrapping_add(5, r9);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 13: IntAdd
                if ALL { f.charge()?; }
                let r8: i64 = i64::wrapping_add(r9, r13);
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                match f.delay(0, r8, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 18.
                // node 19: get "p.bool"
                f.charge()?;
                let r14: bool = rt::bool_of(&f.host_value(2, PinType::Bool).map_err(|e| rt::at_node(19, e))?);
                if ALL {
                    f.set(Reg(14), Value::Bool(r14));
                }
                f.end_block(BlockId(4));
                f.charge()?;
                if r14 { BlockId(5) } else { BlockId(7) }
            }
            5 => {
                if !ALL { f.charge_n(2)?; }
                // Block 5, from node 20.
                // node 21: time
                if ALL { f.charge()?; }
                let r15: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                let r16: i64 = f.tick();
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                // node 20: set "p.int"
                if ALL { f.charge()?; }
                f.host_set(3, Value::Int(r16)).map_err(|e| rt::at_node(20, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 22.
                // node 22: emit "e0"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(22, e))?;
                f.end_block(BlockId(6));
                f.charge()?;
                return Ok(None)
            }
            7 => {
                // Block 7, from node 23.
                // node 23: emit "e1"
                f.charge()?;
                f.emit(1).map_err(|e| rt::at_node(23, e))?;
                if !ALL { f.charge_over(3, &[(0, BlockId(7))])?; }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 8, from node 24.
                // node 25: variable "v1"
                if ALL { f.charge()?; }
                let r17: Vec3 = f.var_as(1, rt::vec3_of).map_err(|e| rt::at_node(25, e))?;
                if ALL {
                    f.set(Reg(17), Value::Vec3(r17));
                }
                // node 24: set "p.vec3"
                if ALL { f.charge()?; }
                f.host_set(4, Value::Vec3(r17)).map_err(|e| rt::at_node(24, e))?;
                f.end_block(BlockId(8));
                f.charge()?;
                return Ok(None)
            }
            9 => {
                // Block 9, from node 26.
                // node 29: get "p.float"
                f.charge()?;
                let r20: f64 = rt::float_of(&f.host_value(5, PinType::Float).map_err(|e| rt::at_node(29, e))?);
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                // node 30: get "p.int"
                f.charge()?;
                let r21: i64 = rt::int_of(&f.host_value(3, PinType::Int).map_err(|e| rt::at_node(30, e))?);
                if ALL {
                    f.set(Reg(21), Value::Int(r21));
                }
                if !ALL { f.charge_n(3)?; }
                // node 28: Int to Float
                if ALL { f.charge()?; }
                let r27: f64 = rt::widen(r21);
                if ALL {
                    f.set(Reg(27), Value::Float(r27));
                }
                // node 28: Eq
                if ALL { f.charge()?; }
                let r19: bool = r20 == r27;
                if ALL {
                    f.set(Reg(19), Value::Bool(r19));
                }
                // node 31: get "p.bool"
                if ALL { f.charge()?; }
                let r22: bool = rt::bool_of(&f.host_value(2, PinType::Bool).map_err(|e| rt::at_node(31, e))?);
                if ALL {
                    f.set(Reg(22), Value::Bool(r22));
                }
                if !ALL { f.charge_end(2, BlockId(9))?; }
                // node 27: BoolOr
                if ALL { f.charge()?; }
                let r18: bool = r19 || r22;
                if ALL {
                    f.set(Reg(18), Value::Bool(r18));
                }
                f.end_block(BlockId(9));
                if ALL { f.charge()?; }
                if r18 { return Ok(None) } else { return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
