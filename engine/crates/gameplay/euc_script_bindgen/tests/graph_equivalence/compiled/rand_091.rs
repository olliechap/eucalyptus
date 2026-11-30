//! Graph `rand_091` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x2415578fc239b13d`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_091`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_091", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x2415578fc239b13d;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Int(1),
            Value::Int(0),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::ZERO))
        .variable("v1", PinType::Vec2, Value::Vec2(Vec2::new(0.5, 1.0)))
        .variable("v2", PinType::Quat, Value::Quat(Quat::IDENTITY))
        .delay(8)
        .host_items(&["p.entity", "probe::pick", "probe::id", "p.int", "p.bool"])
        .events(&["e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .block(2)
        .block(7)
        .delay_block(8, 0, None)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 2.
                // node 5: get "p.entity"
                f.charge()?;
                let r2: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(5, e))?);
                if ALL {
                    f.set(Reg(2), Value::Entity(r2));
                }
                // node 6: get "p.entity"
                f.charge()?;
                let r3: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(6, e))?);
                if ALL {
                    f.set(Reg(3), Value::Entity(r3));
                }
                // node 4: call "probe::pick", directly
                f.charge()?;
                let a0 = r2;
                let a1 = r3;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(4, rt::arg_failed("probe::pick", "b", e)))?;
                let r1: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(1), Value::Entity(r1));
                }
                // node 3: call "probe::pick", directly
                f.charge()?;
                let a0 = r1;
                let a1 = r1;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(3, rt::arg_failed("probe::pick", "b", e)))?;
                let r0: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(0), Value::Entity(r0));
                }
                // node 2: set "p.entity"
                f.charge()?;
                f.host_set(0, Value::Entity(r0)).map_err(|e| rt::at_node(2, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 7.
                // node 7: emit "e1"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(7, e))?;
                if !ALL { f.charge_over(5, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 8.
                // node 12: time
                if ALL { f.charge()?; }
                let r7: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: i64 = f.tick();
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                // node 11: IntMul
                if ALL { f.charge()?; }
                let r6: i64 = i64::wrapping_mul(r8, 1);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 10: IntRem
                if ALL { f.charge()?; }
                let r5: i64 = rt::int_rem(r6, r6);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                // node 15: get "p.int"
                if ALL { f.charge()?; }
                let r11: i64 = rt::int_of(&f.host_value(3, PinType::Int).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 16: get "p.bool"
                f.charge()?;
                let r12: bool = rt::bool_of(&f.host_value(4, PinType::Bool).map_err(|e| rt::at_node(16, e))?);
                if ALL {
                    f.set(Reg(12), Value::Bool(r12));
                }
                // node 14: call "probe::id", directly
                f.charge()?;
                let a0 = r11;
                let a1 = r12;
                f.direct_call();
                let r10: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                if !ALL { f.charge_end(3, BlockId(2))?; }
                // node 13: IntSub
                if ALL { f.charge()?; }
                let r9: i64 = i64::wrapping_sub(r10, 0);
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                // node 9: IntRem
                if ALL { f.charge()?; }
                let r4: i64 = rt::int_rem(r5, r9);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                match f.delay(0, r4, None)? { Some(next) => next, None => return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
