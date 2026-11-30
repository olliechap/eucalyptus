//! Graph `rand_087` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x18b308c9a6dfb9d2`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_087`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_087", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x18b308c9a6dfb9d2;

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
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::new(10.0, 0.5, 2.0, 2.0)),
            Value::Float(-42.125),
        ])
        .variable("v0", PinType::Bool, Value::Bool(true))
        .host_items(&["p.bool", "p.int", "p.vec4", "p.vec2", "p.float"])
        .events(&["e2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(3)), &[Reg(2)])
        .block(4)
        .block(6)
        .block(7)
        .block(9)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 4.
            // node 5: get "p.bool"
            f.charge()?;
            let r3: bool = rt::bool_of(&f.host_value(0, PinType::Bool).map_err(|e| rt::at_node(5, e))?);
            if ALL {
                f.set(Reg(3), Value::Bool(r3));
            }
            // node 4: set "p.bool"
            f.charge()?;
            f.host_set(0, Value::Bool(r3)).map_err(|e| rt::at_node(4, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 6.
            // node 6: emit "e2"
            if ALL { f.charge()?; }
            f.emit(0).map_err(|e| rt::at_node(6, e))?;
            if !ALL { f.charge_over(3, &[(0, BlockId(1))])?; }
            f.end_block(BlockId(1));
            if ALL { f.charge()?; }
            // Block 2, from node 7.
            // node 8: time
            if ALL { f.charge()?; }
            let r4: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(4), Value::Float(r4));
            }
            let r5: i64 = f.tick();
            if ALL {
                f.set(Reg(5), Value::Int(r5));
            }
            // node 7: set "p.int"
            if ALL { f.charge()?; }
            f.host_set(1, Value::Int(r5)).map_err(|e| rt::at_node(7, e))?;
            f.end_block(BlockId(2));
            f.charge()?;
            return Ok(None)
        }
        3 => {
            // Block 3, from node 9.
            // node 13: get "p.vec2"
            f.charge()?;
            let r9: Vec2 = rt::vec2_of(&f.host_value(3, PinType::Vec2).map_err(|e| rt::at_node(13, e))?);
            if ALL {
                f.set(Reg(9), Value::Vec2(r9));
            }
            if !ALL { f.charge_n(2)?; }
            // node 12: Vec2Length
            if ALL { f.charge()?; }
            let r8: f64 = f64::from(r9.length());
            if ALL {
                f.set(Reg(8), Value::Float(r8));
            }
            // node 15: get "p.float"
            if ALL { f.charge()?; }
            let r11: f64 = rt::float_of(&f.host_value(4, PinType::Float).map_err(|e| rt::at_node(15, e))?);
            if ALL {
                f.set(Reg(11), Value::Float(r11));
            }
            if !ALL { f.charge_n(3)?; }
            // node 16: time
            if ALL { f.charge()?; }
            let r12: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(12), Value::Float(r12));
            }
            let r13: i64 = f.tick();
            if ALL {
                f.set(Reg(13), Value::Int(r13));
            }
            // node 14: FloatClamp
            if ALL { f.charge()?; }
            let f0_f = f.float(Reg(0));
            let r10: f64 = rt::float_clamp(f0_f, r11, r12);
            if ALL {
                f.set(Reg(10), Value::Float(r10));
            }
            // node 18: get "p.float"
            if ALL { f.charge()?; }
            let r15: f64 = rt::float_of(&f.host_value(4, PinType::Float).map_err(|e| rt::at_node(18, e))?);
            if ALL {
                f.set(Reg(15), Value::Float(r15));
            }
            // node 19: get "p.float"
            f.charge()?;
            let r16: f64 = rt::float_of(&f.host_value(4, PinType::Float).map_err(|e| rt::at_node(19, e))?);
            if ALL {
                f.set(Reg(16), Value::Float(r16));
            }
            if !ALL { f.charge_n(4)?; }
            // node 17: FloatMul
            if ALL { f.charge()?; }
            let r14: f64 = rt::float_mul(r15, r16);
            if ALL {
                f.set(Reg(14), Value::Float(r14));
            }
            // node 11: Make Vec4
            if ALL { f.charge()?; }
            let r7: Vec4 = Vec4::new(r8 as f32, r10 as f32, -42.125, r14 as f32);
            if ALL {
                f.set(Reg(7), Value::Vec4(r7));
            }
            // node 10: Vec4Sub
            if ALL { f.charge()?; }
            let r6: Vec4 = Vec4::new(10.0, 0.5, 2.0, 2.0) - r7;
            if ALL {
                f.set(Reg(6), Value::Vec4(r6));
            }
            // node 9: set "p.vec4"
            if ALL { f.charge()?; }
            f.host_set(2, Value::Vec4(r6)).map_err(|e| rt::at_node(9, e))?;
            f.end_block(BlockId(3));
            f.charge()?;
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
