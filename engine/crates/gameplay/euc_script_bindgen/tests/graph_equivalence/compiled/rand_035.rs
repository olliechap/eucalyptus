//! Graph `rand_035` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x68296de179b682f4`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_035`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_035", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x68296de179b682f4;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.001),
            Value::Entity(None),
            Value::Float(7.0),
            Value::Entity(None),
            Value::Vec3(Vec3::new(1.0, 10.0, 0.0)),
        ])
        .variable("v0", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .host_items(&["p.bool", "p.entity", "probe::pick", "p.float", "fx.note", "probe::turn"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .block(3)
        .block(6)
        .block(9)
        .block(12)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::turn".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            if !ALL { f.charge_n(4)?; }
            // Block 0, from node 3.
            // node 5: Int to Float
            if ALL { f.charge()?; }
            let f1_f = f.float(Reg(1));
            let r18: f64 = f1_f;
            if ALL {
                f.set(Reg(18), Value::Float(r18));
            }
            // node 5: Ge
            if ALL { f.charge()?; }
            let r3: bool = r18 >= 0.001;
            if ALL {
                f.set(Reg(3), Value::Bool(r3));
            }
            // node 4: BoolNot
            if ALL { f.charge()?; }
            let r2: bool = !r3;
            if ALL {
                f.set(Reg(2), Value::Bool(r2));
            }
            // node 3: set "p.bool"
            if ALL { f.charge()?; }
            f.host_set(0, Value::Bool(r2)).map_err(|e| rt::at_node(3, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 6.
            // node 8: get "p.entity"
            if ALL { f.charge()?; }
            let r5: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(8, e))?);
            if ALL {
                f.set(Reg(5), Value::Entity(r5));
            }
            // node 7: call "probe::pick", directly
            f.charge()?;
            let a0 = r5;
            let a1 = None;
            f.direct_call();
            let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(7, rt::arg_failed("probe::pick", "b", e)))?;
            let r4: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
            if ALL {
                f.set(Reg(4), Value::Entity(r4));
            }
            // node 6: set "p.entity"
            f.charge()?;
            f.host_set(1, Value::Entity(r4)).map_err(|e| rt::at_node(6, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
            f.end_block(BlockId(1));
            if ALL { f.charge()?; }
            // Block 2, from node 9.
            // node 11: get "p.float"
            if ALL { f.charge()?; }
            let r7: f64 = rt::float_of(&f.host_value(3, PinType::Float).map_err(|e| rt::at_node(11, e))?);
            if ALL {
                f.set(Reg(7), Value::Float(r7));
            }
            if !ALL { f.charge_end(2, BlockId(2))?; }
            // node 10: Le
            if ALL { f.charge()?; }
            let r6: bool = r7 <= 7.0;
            if ALL {
                f.set(Reg(6), Value::Bool(r6));
            }
            f.end_block(BlockId(2));
            if ALL { f.charge()?; }
            if r6 { return Ok(None) } else { return Ok(None) }
        }
        3 => {
            // Block 3, from node 12.
            // node 14: get "p.entity"
            f.charge()?;
            let r9: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(14, e))?);
            if ALL {
                f.set(Reg(9), Value::Entity(r9));
            }
            // node 13: call "probe::pick", directly
            f.charge()?;
            let a0 = None;
            let a1 = r9;
            f.direct_call();
            let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(13, rt::arg_failed("probe::pick", "b", e)))?;
            let r8: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
            if ALL {
                f.set(Reg(8), Value::Entity(r8));
            }
            if !ALL { f.charge_n(2)?; }
            // node 18: time
            if ALL { f.charge()?; }
            let r13: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(13), Value::Float(r13));
            }
            let r14: i64 = f.tick();
            if ALL {
                f.set(Reg(14), Value::Int(r14));
            }
            // node 19: get "p.float"
            if ALL { f.charge()?; }
            let r15: f64 = rt::float_of(&f.host_value(3, PinType::Float).map_err(|e| rt::at_node(19, e))?);
            if ALL {
                f.set(Reg(15), Value::Float(r15));
            }
            if !ALL { f.charge_n(4)?; }
            // node 20: time
            if ALL { f.charge()?; }
            let r16: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(16), Value::Float(r16));
            }
            let r17: i64 = f.tick();
            if ALL {
                f.set(Reg(17), Value::Int(r17));
            }
            // node 17: Make Quat
            if ALL { f.charge()?; }
            let r12: Quat = rt::quat_make(r13 as f32, r13 as f32, r15 as f32, r16 as f32);
            if ALL {
                f.set(Reg(12), Value::Quat(r12));
            }
            // node 16: QuatInverse
            if ALL { f.charge()?; }
            let r11: Quat = r12.inverse();
            if ALL {
                f.set(Reg(11), Value::Quat(r11));
            }
            // node 15: call "probe::turn", directly
            if ALL { f.charge()?; }
            let a0 = r11;
            let a1 = Vec3::new(1.0, 10.0, 0.0);
            f.direct_call();
            let r10: Vec3 = crate::probe::api::turn(a0, a1);
            if ALL {
                f.set(Reg(10), Value::Vec3(r10));
            }
            // node 12: call "fx.note"
            f.charge()?;
            f.host_call(4, &[Value::Entity(r8), Value::Vec3(r10)], None).map_err(|e| rt::at_node(12, e))?;
            f.end_block(BlockId(3));
            f.charge()?;
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
