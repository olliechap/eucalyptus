//! Graph `rand_166` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x134b4fa0368f512f`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_166`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_166", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x134b4fa0368f512f;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Quat(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Vec3(Vec3::new(-1.0, -1.0, 0.5)),
            Value::Float(0.0),
            Value::Int(-1),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(5000000000),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Entity, Value::Entity(None))
        .variable("v1", PinType::Int, Value::Int(300))
        .variable("v2", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(0.5, 0.125, 2.0), rotation: Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }, scale: Vec3::new(0.5, 1.0, 2.0) }))
        .delay(13)
        .delay(17)
        .host_items(&["p.quat", "fx.note", "p.vec3", "fx.fail", "p.int"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(4)
        .block(5)
        .block(12)
        .delay_block(13, 0, Some(BlockId(4)))
        .delay_block(17, 1, None)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::ReadWind)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 4.
                // node 4: set "p.quat"
                f.charge()?;
                f.host_set(0, Value::Quat(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 })).map_err(|e| rt::at_node(4, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 5.
                // node 9: get "p.vec3"
                if ALL { f.charge()?; }
                let r7: Vec3 = rt::vec3_of(&f.host_value(2, PinType::Vec3).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(7), Value::Vec3(r7));
                }
                if !ALL { f.charge_n(3)?; }
                // node 8: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r19: f64 = f1_f;
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                // node 8: wind
                if ALL { f.charge()?; }
                let wind = f.wind(r7, r19 as f32);
                let r4: Vec3 = wind.0;
                if ALL {
                    f.set(Reg(4), Value::Vec3(r4));
                }
                let r5: f64 = wind.1;
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                let r6: f64 = wind.2;
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                // node 11: get "p.vec3"
                if ALL { f.charge()?; }
                let r9: Vec3 = rt::vec3_of(&f.host_value(2, PinType::Vec3).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(9), Value::Vec3(r9));
                }
                if !ALL { f.charge_n(5)?; }
                // node 10: Vec3Add
                if ALL { f.charge()?; }
                let r8: Vec3 = r9 + Vec3::new(-1.0, -1.0, 0.5);
                if ALL {
                    f.set(Reg(8), Value::Vec3(r8));
                }
                // node 7: Vec3Sub
                if ALL { f.charge()?; }
                let r3: Vec3 = r4 - r8;
                if ALL {
                    f.set(Reg(3), Value::Vec3(r3));
                }
                // node 6: Int to Float
                if ALL { f.charge()?; }
                let r21: f64 = f1_f;
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                // node 6: Vec3Scale
                if ALL { f.charge()?; }
                let r2: Vec3 = r3 * r21 as f32;
                if ALL {
                    f.set(Reg(2), Value::Vec3(r2));
                }
                // node 5: call "fx.note"
                if ALL { f.charge()?; }
                f.host_call(1, &[Value::Entity(None), Value::Vec3(r2)], None).map_err(|e| rt::at_node(5, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 12.
                // node 12: call "fx.fail"
                if ALL { f.charge()?; }
                let r10: i64 = rt::int_of(&f.host_call_value(3, &[Value::Int(-1)], PinType::Int).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                if !ALL { f.charge_end(4, BlockId(3))?; }
                // Block 3, from node 13.
                // node 16: FloatRound
                if ALL { f.charge()?; }
                let r13: i64 = rt::round_to_int(0.0);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 15: IntMax
                if ALL { f.charge()?; }
                let r12: i64 = i64::max(0, r13);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 14: IntRem
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r11: i64 = rt::int_rem(f1_i, r12);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                match f.delay(0, r11, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                if !ALL { f.charge_n(2)?; }
                // Block 4, from node 17.
                // node 16: FloatRound
                if ALL { f.charge()?; }
                let r13: i64 = rt::round_to_int(0.0);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 20: get "p.int"
                if ALL { f.charge()?; }
                let r16: i64 = rt::int_of(&f.host_value(4, PinType::Int).map_err(|e| rt::at_node(20, e))?);
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                if !ALL { f.charge_end(3, BlockId(4))?; }
                // node 19: IntSub
                if ALL { f.charge()?; }
                let r15: i64 = i64::wrapping_sub(r13, r16);
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                // node 18: IntMax
                if ALL { f.charge()?; }
                let r14: i64 = i64::max(5000000000, r15);
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                match f.delay(1, r14, None)? { Some(next) => next, None => return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
