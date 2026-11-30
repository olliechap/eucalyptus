//! Graph `rand_103` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x158aecef70aec6ee`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_103`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_103", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x158aecef70aec6ee;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec2(Vec2::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Int(0),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Bool(false),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Bool, Value::Bool(false))
        .variable("v1", PinType::Quat, Value::Quat(Quat::IDENTITY))
        .variable("v2", PinType::Int, Value::Int(-5))
        .host_items(&["p.transform", "probe::place", "p.vec2", "p.vec4", "p.int", "p.bool"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(1)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, Some(BlockId(2)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(6)
        .block(16)
        .block(18)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::CallFunction("probe::place".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 6.
                // node 8: get "p.transform"
                f.charge()?;
                let r4: Transform = rt::transform_of(&f.host_value(0, PinType::Transform).map_err(|e| rt::at_node(8, e))?);
                if ALL {
                    f.set(Reg(4), Value::Transform(r4));
                }
                // node 11: get "p.vec2"
                f.charge()?;
                let r7: Vec2 = rt::vec2_of(&f.host_value(2, PinType::Vec2).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(7), Value::Vec2(r7));
                }
                // node 12: get "p.vec4"
                f.charge()?;
                let r8: Vec4 = rt::vec4_of(&f.host_value(3, PinType::Vec4).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(8), Value::Vec4(r8));
                }
                // node 13: get "p.int"
                f.charge()?;
                let r9: i64 = rt::int_of(&f.host_value(4, PinType::Int).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                if !ALL { f.charge_n(2)?; }
                // node 10: Int to Float
                if ALL { f.charge()?; }
                let r19: f64 = rt::widen(r9);
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                // node 10: call "probe::place", directly
                if ALL { f.charge()?; }
                let a0 = r4;
                let a1 = r7;
                let a2 = r8;
                let a3 = r19;
                f.direct_call();
                let r6: Transform = crate::probe::api::place(a0, a1, a2, a3);
                if ALL {
                    f.set(Reg(6), Value::Transform(r6));
                }
                // node 15: get "p.transform"
                f.charge()?;
                let r11: Transform = rt::transform_of(&f.host_value(0, PinType::Transform).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(11), Value::Transform(r11));
                }
                if !ALL { f.charge_n(4)?; }
                // node 14: TransformInverse
                if ALL { f.charge()?; }
                let r10: Transform = r11.inverse();
                if ALL {
                    f.set(Reg(10), Value::Transform(r10));
                }
                // node 9: TransformMul
                if ALL { f.charge()?; }
                let r5: Transform = r6.mul_transform(&r10);
                if ALL {
                    f.set(Reg(5), Value::Transform(r5));
                }
                // node 7: TransformMul
                if ALL { f.charge()?; }
                let r3: Transform = r4.mul_transform(&r5);
                if ALL {
                    f.set(Reg(3), Value::Transform(r3));
                }
                // node 6: set "p.transform"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Transform(r3)).map_err(|e| rt::at_node(6, e))?;
                f.end_block(BlockId(0));
                f.charge()?;
                BlockId(0)
            }
            1 => {
                // Block 1, from node 16.
                // node 17: get "p.bool"
                f.charge()?;
                let r12: bool = rt::bool_of(&f.host_value(5, PinType::Bool).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(12), Value::Bool(r12));
                }
                // node 16: set "p.bool"
                f.charge()?;
                f.host_set(5, Value::Bool(r12)).map_err(|e| rt::at_node(16, e))?;
                f.end_block(BlockId(1));
                f.charge()?;
                return Ok(None)
            }
            2 => {
                if !ALL { f.charge_n(4)?; }
                // Block 2, from node 18.
                // node 22: time
                if ALL { f.charge()?; }
                let r16: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                let r17: i64 = f.tick();
                if ALL {
                    f.set(Reg(17), Value::Int(r17));
                }
                // node 21: FloatNeg
                if ALL { f.charge()?; }
                let r15: f64 = -r16;
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                // node 20: Make Vec2
                if ALL { f.charge()?; }
                let r14: Vec2 = Vec2::new(0.0, r15 as f32);
                if ALL {
                    f.set(Reg(14), Value::Vec2(r14));
                }
                // node 23: get "p.vec2"
                if ALL { f.charge()?; }
                let r18: Vec2 = rt::vec2_of(&f.host_value(2, PinType::Vec2).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(18), Value::Vec2(r18));
                }
                if !ALL { f.charge_n(2)?; }
                // node 19: Vec2Add
                if ALL { f.charge()?; }
                let r13: Vec2 = r14 + r18;
                if ALL {
                    f.set(Reg(13), Value::Vec2(r13));
                }
                // node 18: set "p.vec2"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Vec2(r13)).map_err(|e| rt::at_node(18, e))?;
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
