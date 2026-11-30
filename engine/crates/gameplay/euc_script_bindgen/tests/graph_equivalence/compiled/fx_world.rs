//! Graph `fx_world` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x74630acff1041ba7`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `fx_world`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("fx_world", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x74630acff1041ba7;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .host_items(&["p.vec3", "p.float", "fx.mix"])
        .entry(1, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .block(5)
        .block(7)
        .block(9)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::ReadWind)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 5.
            // node 3: get "p.vec3"
            f.charge()?;
            let r5: Vec3 = rt::vec3_of(&f.host_value(0, PinType::Vec3).map_err(|e| rt::at_node(3, e))?);
            if ALL {
                f.set(Reg(5), Value::Vec3(r5));
            }
            // node 4: get "p.float"
            f.charge()?;
            let r6: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(4, e))?);
            if ALL {
                f.set(Reg(6), Value::Float(r6));
            }
            if !ALL { f.charge_n(2)?; }
            // node 2: wind
            if ALL { f.charge()?; }
            let wind = f.wind(r5, r6 as f32);
            let r2: Vec3 = wind.0;
            if ALL {
                f.set(Reg(2), Value::Vec3(r2));
            }
            let r3: f64 = wind.1;
            if ALL {
                f.set(Reg(3), Value::Float(r3));
            }
            let r4: f64 = wind.2;
            if ALL {
                f.set(Reg(4), Value::Float(r4));
            }
            // node 5: set "p.vec3"
            if ALL { f.charge()?; }
            f.host_set(0, Value::Vec3(r2)).map_err(|e| rt::at_node(5, e))?;
            if !ALL { f.charge_over(3, &[(0, BlockId(0))])?; }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 7.
            // node 6: time
            if ALL { f.charge()?; }
            let r7: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(7), Value::Float(r7));
            }
            let r8: i64 = f.tick();
            if ALL {
                f.set(Reg(8), Value::Int(r8));
            }
            // node 3: get "p.vec3"
            if ALL { f.charge()?; }
            let r5: Vec3 = rt::vec3_of(&f.host_value(0, PinType::Vec3).map_err(|e| rt::at_node(3, e))?);
            if ALL {
                f.set(Reg(5), Value::Vec3(r5));
            }
            // node 4: get "p.float"
            f.charge()?;
            let r6: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(4, e))?);
            if ALL {
                f.set(Reg(6), Value::Float(r6));
            }
            if !ALL { f.charge_n(2)?; }
            // node 2: wind
            if ALL { f.charge()?; }
            let wind = f.wind(r5, r6 as f32);
            let r2: Vec3 = wind.0;
            if ALL {
                f.set(Reg(2), Value::Vec3(r2));
            }
            let r3: f64 = wind.1;
            if ALL {
                f.set(Reg(3), Value::Float(r3));
            }
            let r4: f64 = wind.2;
            if ALL {
                f.set(Reg(4), Value::Float(r4));
            }
            // node 7: call "fx.mix"
            if ALL { f.charge()?; }
            let r9: f64 = rt::float_of(&f.host_call_value(2, &[Value::Int(r8), Value::Float(r4)], PinType::Float).map_err(|e| rt::at_node(7, e))?);
            if ALL {
                f.set(Reg(9), Value::Float(r9));
            }
            if !ALL { f.charge_over(3, &[(0, BlockId(1))])?; }
            f.end_block(BlockId(1));
            if ALL { f.charge()?; }
            // Block 2, from node 9.
            // node 6: time
            if ALL { f.charge()?; }
            let r7: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(7), Value::Float(r7));
            }
            let r8: i64 = f.tick();
            if ALL {
                f.set(Reg(8), Value::Int(r8));
            }
            // node 3: get "p.vec3"
            if ALL { f.charge()?; }
            let r5: Vec3 = rt::vec3_of(&f.host_value(0, PinType::Vec3).map_err(|e| rt::at_node(3, e))?);
            if ALL {
                f.set(Reg(5), Value::Vec3(r5));
            }
            // node 4: get "p.float"
            f.charge()?;
            let r6: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(4, e))?);
            if ALL {
                f.set(Reg(6), Value::Float(r6));
            }
            if !ALL { f.charge_n(3)?; }
            // node 2: wind
            if ALL { f.charge()?; }
            let wind = f.wind(r5, r6 as f32);
            let r2: Vec3 = wind.0;
            if ALL {
                f.set(Reg(2), Value::Vec3(r2));
            }
            let r3: f64 = wind.1;
            if ALL {
                f.set(Reg(3), Value::Float(r3));
            }
            let r4: f64 = wind.2;
            if ALL {
                f.set(Reg(4), Value::Float(r4));
            }
            // node 8: FloatAdd
            if ALL { f.charge()?; }
            let r10: f64 = rt::float_add(r7, r3);
            if ALL {
                f.set(Reg(10), Value::Float(r10));
            }
            // node 9: set "p.float"
            if ALL { f.charge()?; }
            f.host_set(1, Value::Float(r10)).map_err(|e| rt::at_node(9, e))?;
            f.end_block(BlockId(2));
            f.charge()?;
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
