//! Graph `rand_079` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x562e413b0b0c07f8`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_079`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_079", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x562e413b0b0c07f8;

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
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Bool, Value::Bool(false))
        .variable("v1", PinType::Vec4, Value::Vec4(Vec4::new(0.5, 0.125, -3.25, 2.0)))
        .variable("v2", PinType::Vec3, Value::Vec3(Vec3::new(0.0, 0.125, -3.25)))
        .variable("v3", PinType::Int, Value::Int(0))
        .host_items(&["p.float", "p.quat"])
        .events(&["e2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .block(5)
        .block(6)
        .block(13)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 5.
                // node 5: emit "e2"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(5, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 6.
                // node 10: get "p.float"
                if ALL { f.charge()?; }
                let r9: f64 = rt::float_of(&f.host_value(0, PinType::Float).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                if !ALL { f.charge_n(3)?; }
                // node 11: time
                if ALL { f.charge()?; }
                let r10: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: i64 = f.tick();
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 9: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r19: f64 = f1_f;
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                // node 12: get "p.float"
                if ALL { f.charge()?; }
                let r12: f64 = rt::float_of(&f.host_value(0, PinType::Float).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                if !ALL { f.charge_end(4, BlockId(1))?; }
                // node 9: Make Vec4
                if ALL { f.charge()?; }
                let r8: Vec4 = Vec4::new(r9 as f32, r10 as f32, r19 as f32, r12 as f32);
                if ALL {
                    f.set(Reg(8), Value::Vec4(r8));
                }
                // node 8: Break Vec4
                if ALL { f.charge()?; }
                let r4: f64 = f64::from(r8.x);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                let r5: f64 = f64::from(r8.y);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                let r6: f64 = f64::from(r8.z);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: f64 = f64::from(r8.w);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                // node 7: Eq
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let r3: bool = f0_f == r5;
                if ALL {
                    f.set(Reg(3), Value::Bool(r3));
                }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                if r3 { BlockId(2) } else { return Ok(None) }
            }
            2 => {
                if !ALL { f.charge_n(2)?; }
                // Block 2, from node 13.
                // node 11: time
                if ALL { f.charge()?; }
                let r10: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: i64 = f.tick();
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 17: get "p.quat"
                if ALL { f.charge()?; }
                let r18: Quat = rt::quat_of(&f.host_value(1, PinType::Quat).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(18), Value::Quat(r18));
                }
                if !ALL { f.charge_end(4, BlockId(2))?; }
                // node 16: QuatToEuler
                if ALL { f.charge()?; }
                let r17: Vec3 = rt::quat_to_euler(r18);
                if ALL {
                    f.set(Reg(17), Value::Vec3(r17));
                }
                // node 15: BreakVec3
                if ALL { f.charge()?; }
                let r14: f64 = f64::from(r17.x);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                let r15: f64 = f64::from(r17.y);
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                let r16: f64 = f64::from(r17.z);
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                // node 14: Le
                if ALL { f.charge()?; }
                let r13: bool = r10 <= r16;
                if ALL {
                    f.set(Reg(13), Value::Bool(r13));
                }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                if r13 { return Ok(None) } else { return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
