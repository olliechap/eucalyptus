//! Graph `rand_000` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x4e62f5629622402c`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_000`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_000", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x4e62f5629622402c;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Float(-3.75),
            Value::Vec3(Vec3::ZERO),
        ])
        .variable("v0", PinType::Bool, Value::Bool(false))
        .variable("v1", PinType::Vec2, Value::Vec2(Vec2::new(2.0, 0.5)))
        .variable("v2", PinType::Vec2, Value::Vec2(Vec2::new(10.0, 10.0)))
        .variable("v3", PinType::Bool, Value::Bool(false))
        .do_once(21, false)
        .delay(22)
        .host_items(&["p.vec3", "probe::turn", "fx.spin", "p.quat", "p.float", "p.vec2", "p.int"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerExit { trigger: Some("t2".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .entry(6, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(7)
        .block(14)
        .block(16)
        .block(19)
        .block(21)
        .block(21)
        .delay_block(22, 1, None)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.spin".to_string()))
        .capability(HostCapability::CallFunction("probe::turn".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 7.
                // node 10: get "p.quat"
                f.charge()?;
                let r5: Quat = rt::quat_of(&f.host_value(3, PinType::Quat).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(5), Value::Quat(r5));
                }
                // node 12: get "p.float"
                f.charge()?;
                let r7: f64 = rt::float_of(&f.host_value(4, PinType::Float).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                if !ALL { f.charge_n(3)?; }
                // node 13: time
                if ALL { f.charge()?; }
                let r8: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                let r9: i64 = f.tick();
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                // node 11: FloatLerp
                if ALL { f.charge()?; }
                let r6: f64 = rt::float_lerp(r7, r8, -3.75);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                // node 9: call "fx.spin"
                if ALL { f.charge()?; }
                let r4: Quat = rt::quat_of(&f.host_call_value(2, &[Value::Quat(r5), Value::Float(r6)], PinType::Quat).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(4), Value::Quat(r4));
                }
                // node 8: call "probe::turn", directly
                f.charge()?;
                let a0 = r4;
                let a1 = Vec3::ZERO;
                f.direct_call();
                let r3: Vec3 = crate::probe::api::turn(a0, a1);
                if ALL {
                    f.set(Reg(3), Value::Vec3(r3));
                }
                // node 7: set "p.vec3"
                f.charge()?;
                f.host_set(0, Value::Vec3(r3)).map_err(|e| rt::at_node(7, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 14.
                // node 15: get "p.quat"
                if ALL { f.charge()?; }
                let r10: Quat = rt::quat_of(&f.host_value(3, PinType::Quat).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(10), Value::Quat(r10));
                }
                // node 14: set "p.quat"
                f.charge()?;
                f.host_set(3, Value::Quat(r10)).map_err(|e| rt::at_node(14, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 16.
                // node 18: get "p.vec2"
                if ALL { f.charge()?; }
                let r13: Vec2 = rt::vec2_of(&f.host_value(5, PinType::Vec2).map_err(|e| rt::at_node(18, e))?);
                if ALL {
                    f.set(Reg(13), Value::Vec2(r13));
                }
                if !ALL { f.charge_n(2)?; }
                // node 17: Vec2Add
                if ALL { f.charge()?; }
                let r12: Vec2 = r13 + r13;
                if ALL {
                    f.set(Reg(12), Value::Vec2(r12));
                }
                // node 16: set variable "v1"
                if ALL { f.charge()?; }
                f.store_var(1, Value::Vec2(r12)).map_err(|e| rt::at_node(16, e))?;
                if !ALL { f.charge_end(2, BlockId(2))?; }
                // node 16: Copy
                if ALL { f.charge()?; }
                let r11: Vec2 = r12;
                if ALL {
                    f.set(Reg(11), Value::Vec2(r11));
                }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            3 => {
                if !ALL { f.charge_n(2)?; }
                // Block 3, from node 19.
                // node 20: variable "v1"
                if ALL { f.charge()?; }
                let r15: Vec2 = f.var_as(1, rt::vec2_of).map_err(|e| rt::at_node(20, e))?;
                if ALL {
                    f.set(Reg(15), Value::Vec2(r15));
                }
                // node 19: set variable "v2"
                if ALL { f.charge()?; }
                f.store_var(2, Value::Vec2(r15)).map_err(|e| rt::at_node(19, e))?;
                if !ALL { f.charge_over(3, &[(1, BlockId(3)), (2, BlockId(5))])?; }
                // node 19: Copy
                if ALL { f.charge()?; }
                let r14: Vec2 = r15;
                if ALL {
                    f.set(Reg(14), Value::Vec2(r14));
                }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 5, from node 21.
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                match f.do_once(0, true, Some(BlockId(6)))? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 21.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.do_once(0, false, Some(BlockId(6)))? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 22.
                // node 23: get "p.int"
                f.charge()?;
                let r16: i64 = rt::int_of(&f.host_value(6, PinType::Int).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                f.end_block(BlockId(6));
                f.charge()?;
                match f.delay(1, r16, None)? { Some(next) => next, None => return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
