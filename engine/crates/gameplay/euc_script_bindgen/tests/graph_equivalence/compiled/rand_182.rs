//! Graph `rand_182` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xdbae3bcc1482898b`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_182`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_182", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xdbae3bcc1482898b;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Int(0),
            Value::Float(0.0),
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
            Value::Transform(Transform { translation: Vec3::new(0.0, 2.0, -3.25), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(-1.0, -1.0, 0.5) }),
            Value::Transform(Transform { translation: Vec3::new(0.0, 2.0, -3.25), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(-1.0, -1.0, 0.5) }),
            Value::Int(1),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(65536),
            Value::Int(300),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::new(10.0, 0.5, 2.0, -1.0)))
        .variable("v1", PinType::Vec4, Value::Vec4(Vec4::ZERO))
        .variable("v2", PinType::Bool, Value::Bool(true))
        .delay(14)
        .host_items(&["p.vec3", "p.quat", "fx.fail", "p.float"])
        .events(&["e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(7)), &[])
        .block(4)
        .block(6)
        .block(7)
        .block(8)
        .block(9)
        .block(10)
        .block(11)
        .block(13)
        .delay_block(14, 0, None)
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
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
                if !ALL { f.charge_n(2)?; }
                // Block 0, from node 4.
                // node 5: Break Transform
                if ALL { f.charge()?; }
                let r2: Vec3 = Transform { translation: Vec3::new(0.0, 2.0, -3.25), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(-1.0, -1.0, 0.5) }.translation;
                if ALL {
                    f.set(Reg(2), Value::Vec3(r2));
                }
                let r3: Quat = Transform { translation: Vec3::new(0.0, 2.0, -3.25), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(-1.0, -1.0, 0.5) }.rotation;
                if ALL {
                    f.set(Reg(3), Value::Quat(r3));
                }
                let r4: Vec3 = Transform { translation: Vec3::new(0.0, 2.0, -3.25), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(-1.0, -1.0, 0.5) }.scale;
                if ALL {
                    f.set(Reg(4), Value::Vec3(r4));
                }
                // node 4: set "p.vec3"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Vec3(r2)).map_err(|e| rt::at_node(4, e))?;
                if !ALL { f.charge_over(3, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 6.
                // node 5: Break Transform
                if ALL { f.charge()?; }
                let r2: Vec3 = Transform { translation: Vec3::new(0.0, 2.0, -3.25), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(-1.0, -1.0, 0.5) }.translation;
                if ALL {
                    f.set(Reg(2), Value::Vec3(r2));
                }
                let r3: Quat = Transform { translation: Vec3::new(0.0, 2.0, -3.25), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(-1.0, -1.0, 0.5) }.rotation;
                if ALL {
                    f.set(Reg(3), Value::Quat(r3));
                }
                let r4: Vec3 = Transform { translation: Vec3::new(0.0, 2.0, -3.25), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(-1.0, -1.0, 0.5) }.scale;
                if ALL {
                    f.set(Reg(4), Value::Vec3(r4));
                }
                // node 6: set "p.quat"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Quat(r3)).map_err(|e| rt::at_node(6, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 7.
                // node 7: call "fx.fail"
                if ALL { f.charge()?; }
                let r5: i64 = rt::int_of(&f.host_call_value(2, &[Value::Int(1)], PinType::Int).map_err(|e| rt::at_node(7, e))?);
                f.set(Reg(5), Value::Int(r5));
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 8.
                f.end_block(BlockId(3));
                f.charge()?;
                if false { return Ok(None) } else { BlockId(4) }
            }
            4 => {
                // Block 4, from node 9.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.sequence_first(&[Some(BlockId(5)), Some(BlockId(6))]) { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 10.
                // node 10: emit "e1"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(10, e))?;
                f.end_block(BlockId(5));
                f.charge()?;
                return Ok(None)
            }
            6 => {
                if !ALL { f.charge_n(4)?; }
                // Block 6, from node 11.
                // node 12: Int to Float
                if ALL { f.charge()?; }
                let f5_f = f.float(Reg(5));
                let r21: f64 = f5_f;
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                // node 12: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r22: f64 = f1_f;
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                // node 12: FloatMul
                if ALL { f.charge()?; }
                let r6: f64 = rt::float_mul(r21, r22);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                // node 11: set "p.float"
                if ALL { f.charge()?; }
                f.host_set(3, Value::Float(r6)).map_err(|e| rt::at_node(11, e))?;
                f.end_block(BlockId(6));
                f.charge()?;
                return Ok(None)
            }
            7 => {
                // Block 7, from node 13.
                // node 13: set "p.float"
                f.charge()?;
                f.host_set(3, Value::Float(0.0)).map_err(|e| rt::at_node(13, e))?;
                if !ALL { f.charge_over(10, &[(0, BlockId(7)), (9, BlockId(8))])?; }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 8, from node 14.
                // node 18: time
                if ALL { f.charge()?; }
                let r10: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: i64 = f.tick();
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 17: IntMin
                if ALL { f.charge()?; }
                let f5_i = f.int(Reg(5));
                let r9: i64 = i64::min(f5_i, r11);
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                // node 16: IntRem
                if ALL { f.charge()?; }
                let r8: i64 = rt::int_rem(f5_i, r9);
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                // node 20: IntAdd
                if ALL { f.charge()?; }
                let r13: i64 = i64::wrapping_add(r8, 65536);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 22: time
                if ALL { f.charge()?; }
                let r15: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                let r16: i64 = f.tick();
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                // node 21: IntSub
                if ALL { f.charge()?; }
                let r14: i64 = i64::wrapping_sub(r16, 300);
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                // node 19: IntMin
                if ALL { f.charge()?; }
                let r12: i64 = i64::min(r13, r14);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 15: IntSub
                if ALL { f.charge()?; }
                let r7: i64 = i64::wrapping_sub(r8, r12);
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                match f.delay(0, r7, None)? { Some(next) => next, None => return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
