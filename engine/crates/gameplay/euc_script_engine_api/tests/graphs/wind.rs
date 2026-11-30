//! Graph `wind` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `81ade173f2a14700128cad205b3d7d51`, program fingerprint `0xa75b076dd8dc4401`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `wind`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<euc_ecs::World> = CompiledGraph::new("wind", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xa75b076dd8dc4401;

type F<'r> = Frame<'r, euc_ecs::World>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x81ade173f2a14700128cad205b3d7d51, 0, 1)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("pos", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .variable("alt", PinType::Float, Value::Float(0.0))
        .variable("velocity", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .variable("speed", PinType::Float, Value::Float(0.0))
        .variable("gust", PinType::Float, Value::Float(0.0))
        .host_items(&["euc_weather::wind::velocity", "euc_weather::wind::speed", "euc_weather::wind::gust"])
        .entry(1, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .block(7)
        .block(8)
        .block(9)
        .capability(HostCapability::CallFunction("euc_weather::wind::gust".to_string()))
        .capability(HostCapability::CallFunction("euc_weather::wind::speed".to_string()))
        .capability(HostCapability::CallFunction("euc_weather::wind::velocity".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 7.
            if !ALL { f.charge_n(3)?; }
            // node 2: variable "pos"
            if ALL { f.charge()?; }
            let r2: Vec3 = rt::vec3_of(&f.var(0).map_err(|e| rt::at_node(2, e))?);
            if ALL {
                f.set(Reg(2), Value::Vec3(r2));
            }
            // node 3: variable "alt"
            if ALL { f.charge()?; }
            let r3: f64 = rt::float_of(&f.var(1).map_err(|e| rt::at_node(3, e))?);
            if ALL {
                f.set(Reg(3), Value::Float(r3));
            }
            // node 4: call "euc_weather::wind::velocity", directly
            if ALL { f.charge()?; }
            let a0 = r2;
            let a1 = r3;
            let cx = f.direct_call();
            let a1 = a1 as f32;
            let r4: Vec3 = euc_weather::wind::velocity(rt::lend(&*cx), a0, a1).map_err(|e| rt::at_node(4, rt::failed("euc_weather::wind::velocity", e)))?;
            if ALL {
                f.set(Reg(4), Value::Vec3(r4));
            }
            // node 7: set variable "velocity"
            f.charge()?;
            f.store_var(2, Value::Vec3(r4)).map_err(|e| rt::at_node(7, e))?;
            if !ALL { f.charge_end(2, BlockId(0))?; }
            // node 7: Copy
            if ALL { f.charge()?; }
            let r7: Vec3 = r4;
            if ALL {
                f.set(Reg(7), Value::Vec3(r7));
            }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 8.
            if !ALL { f.charge_n(3)?; }
            // node 2: variable "pos"
            if ALL { f.charge()?; }
            let r2: Vec3 = rt::vec3_of(&f.var(0).map_err(|e| rt::at_node(2, e))?);
            if ALL {
                f.set(Reg(2), Value::Vec3(r2));
            }
            // node 3: variable "alt"
            if ALL { f.charge()?; }
            let r3: f64 = rt::float_of(&f.var(1).map_err(|e| rt::at_node(3, e))?);
            if ALL {
                f.set(Reg(3), Value::Float(r3));
            }
            // node 5: call "euc_weather::wind::speed", directly
            if ALL { f.charge()?; }
            let a0 = r2;
            let a1 = r3;
            let cx = f.direct_call();
            let a1 = a1 as f32;
            let r5: f64 = f64::from(euc_weather::wind::speed(rt::lend(&*cx), a0, a1).map_err(|e| rt::at_node(5, rt::failed("euc_weather::wind::speed", e)))?);
            if ALL {
                f.set(Reg(5), Value::Float(r5));
            }
            // node 8: set variable "speed"
            f.charge()?;
            f.store_var(3, Value::Float(r5)).map_err(|e| rt::at_node(8, e))?;
            if !ALL { f.charge_end(2, BlockId(1))?; }
            // node 8: Copy
            if ALL { f.charge()?; }
            let r8: f64 = r5;
            if ALL {
                f.set(Reg(8), Value::Float(r8));
            }
            f.end_block(BlockId(1));
            if ALL { f.charge()?; }
            // Block 2, from node 9.
            if !ALL { f.charge_n(3)?; }
            // node 2: variable "pos"
            if ALL { f.charge()?; }
            let r2: Vec3 = rt::vec3_of(&f.var(0).map_err(|e| rt::at_node(2, e))?);
            if ALL {
                f.set(Reg(2), Value::Vec3(r2));
            }
            // node 3: variable "alt"
            if ALL { f.charge()?; }
            let r3: f64 = rt::float_of(&f.var(1).map_err(|e| rt::at_node(3, e))?);
            if ALL {
                f.set(Reg(3), Value::Float(r3));
            }
            // node 6: call "euc_weather::wind::gust", directly
            if ALL { f.charge()?; }
            let a0 = r2;
            let a1 = r3;
            let cx = f.direct_call();
            let a1 = a1 as f32;
            let r6: f64 = f64::from(euc_weather::wind::gust(rt::lend(&*cx), a0, a1).map_err(|e| rt::at_node(6, rt::failed("euc_weather::wind::gust", e)))?);
            if ALL {
                f.set(Reg(6), Value::Float(r6));
            }
            // node 9: set variable "gust"
            f.charge()?;
            f.store_var(4, Value::Float(r6)).map_err(|e| rt::at_node(9, e))?;
            if !ALL { f.charge_end(2, BlockId(2))?; }
            // node 9: Copy
            if ALL { f.charge()?; }
            let r9: f64 = r6;
            if ALL {
                f.set(Reg(9), Value::Float(r9));
            }
            f.end_block(BlockId(2));
            if ALL { f.charge()?; }
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
