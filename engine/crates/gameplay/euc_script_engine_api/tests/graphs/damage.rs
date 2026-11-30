//! Graph `damage` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `6c1c08d1482f6e4c1574d2504ad0622d`, program fingerprint `0x2832f1cf3424a6e2`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `damage`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<euc_ecs::World> = CompiledGraph::new("damage", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x2832f1cf3424a6e2;

type F<'r> = Frame<'r, euc_ecs::World>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x6c1c08d1482f6e4c1574d2504ad0622d, 0, 1)
        .registers(&[
            Value::Entity(None),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(42.5),
        ])
        .variable("target", PinType::Entity, Value::Entity(None))
        .variable("attribute", PinType::Int, Value::Int(1))
        .variable("health", PinType::Float, Value::Float(0.0))
        .variable("alive", PinType::Bool, Value::Bool(false))
        .variable("current", PinType::Float, Value::Float(0.0))
        .variable("base", PinType::Float, Value::Float(0.0))
        .variable("revived", PinType::Bool, Value::Bool(false))
        .host_items(&["euc_gameplay::damage::is_alive", "euc_gameplay::damage::revive", "euc_gameplay::damage::health", "euc_gameplay::attributes::current", "euc_gameplay::attributes::base"])
        .events(&["read"])
        .entry(7, EntryEvent::Tick, Some(BlockId(0)), &[Reg(6), Reg(7)])
        .entry(12, EntryEvent::Custom { name: "read".to_string() }, Some(BlockId(4)), &[])
        .block(8)
        .block(9)
        .block(10)
        .block(11)
        .block(13)
        .block(14)
        .block(15)
        .block(16)
        .capability(HostCapability::CallFunction("euc_gameplay::attributes::base".to_string()))
        .capability(HostCapability::CallFunction("euc_gameplay::attributes::current".to_string()))
        .capability(HostCapability::CallFunction("euc_gameplay::damage::health".to_string()))
        .capability(HostCapability::CallFunction("euc_gameplay::damage::is_alive".to_string()))
        .capability(HostCapability::CallFunction("euc_gameplay::damage::revive".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                if !ALL { f.charge_n(2)?; }
                // Block 0, from node 8.
                // node 1: variable "target"
                if ALL { f.charge()?; }
                let r0: Option<Entity> = f.var_as(0, rt::entity_of).map_err(|e| rt::at_node(1, e))?;
                if ALL {
                    f.set(Reg(0), Value::Entity(r0));
                }
                // node 3: call "euc_gameplay::damage::is_alive", directly
                if ALL { f.charge()?; }
                let a0 = r0;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(3, rt::arg_failed("euc_gameplay::damage::is_alive", "target", e)))?;
                let r2: bool = euc_gameplay::script_api::damage::is_alive(rt::lend(&*cx), a0);
                if ALL {
                    f.set(Reg(2), Value::Bool(r2));
                }
                // node 8: set variable "alive"
                f.charge()?;
                f.store_var(3, Value::Bool(r2)).map_err(|e| rt::at_node(8, e))?;
                if !ALL { f.charge_over(4, &[(1, BlockId(0))])?; }
                // node 8: Copy
                if ALL { f.charge()?; }
                let r8: bool = r2;
                if ALL {
                    f.set(Reg(8), Value::Bool(r8));
                }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 9.
                // node 1: variable "target"
                if ALL { f.charge()?; }
                let r0: Option<Entity> = f.var_as(0, rt::entity_of).map_err(|e| rt::at_node(1, e))?;
                if ALL {
                    f.set(Reg(0), Value::Entity(r0));
                }
                // node 3: call "euc_gameplay::damage::is_alive", directly
                if ALL { f.charge()?; }
                let a0 = r0;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(3, rt::arg_failed("euc_gameplay::damage::is_alive", "target", e)))?;
                let r2: bool = euc_gameplay::script_api::damage::is_alive(rt::lend(&*cx), a0);
                if ALL {
                    f.set(Reg(2), Value::Bool(r2));
                }
                f.end_block(BlockId(1));
                f.charge()?;
                if r2 { BlockId(7) } else { BlockId(2) }
            }
            2 => {
                if !ALL { f.charge_n(2)?; }
                // Block 2, from node 10.
                // node 1: variable "target"
                if ALL { f.charge()?; }
                let r0: Option<Entity> = f.var_as(0, rt::entity_of).map_err(|e| rt::at_node(1, e))?;
                if ALL {
                    f.set(Reg(0), Value::Entity(r0));
                }
                // node 10: call "euc_gameplay::damage::revive", directly
                if ALL { f.charge()?; }
                let a0 = r0;
                let a1 = 42.5;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(10, rt::arg_failed("euc_gameplay::damage::revive", "target", e)))?;
                let a1 = a1 as f32;
                let r9: bool = euc_gameplay::revive(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(9), Value::Bool(r9));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(2))])?; }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                // Block 3, from node 11.
                // node 11: set variable "revived"
                if ALL { f.charge()?; }
                f.store_var(6, Value::Bool(r9)).map_err(|e| rt::at_node(11, e))?;
                if !ALL { f.charge_end(2, BlockId(3))?; }
                // node 11: Copy
                if ALL { f.charge()?; }
                let r10: bool = r9;
                if ALL {
                    f.set(Reg(10), Value::Bool(r10));
                }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                BlockId(7)
            }
            4 => {
                if !ALL { f.charge_n(2)?; }
                // Block 4, from node 13.
                // node 1: variable "target"
                if ALL { f.charge()?; }
                let r0: Option<Entity> = f.var_as(0, rt::entity_of).map_err(|e| rt::at_node(1, e))?;
                if ALL {
                    f.set(Reg(0), Value::Entity(r0));
                }
                // node 4: call "euc_gameplay::damage::health", directly
                if ALL { f.charge()?; }
                let a0 = r0;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(4, rt::arg_failed("euc_gameplay::damage::health", "target", e)))?;
                let r3: f64 = f64::from(euc_gameplay::script_api::damage::health(rt::lend(&*cx), a0).map_err(|e| rt::at_node(4, rt::failed("euc_gameplay::damage::health", e)))?);
                if ALL {
                    f.set(Reg(3), Value::Float(r3));
                }
                // node 13: set variable "health"
                f.charge()?;
                f.store_var(2, Value::Float(r3)).map_err(|e| rt::at_node(13, e))?;
                if !ALL { f.charge_over(5, &[(1, BlockId(4))])?; }
                // node 13: Copy
                if ALL { f.charge()?; }
                let r11: f64 = r3;
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 14.
                // node 1: variable "target"
                if ALL { f.charge()?; }
                let r0: Option<Entity> = f.var_as(0, rt::entity_of).map_err(|e| rt::at_node(1, e))?;
                if ALL {
                    f.set(Reg(0), Value::Entity(r0));
                }
                // node 2: variable "attribute"
                if ALL { f.charge()?; }
                let r1: i64 = f.var_as(1, rt::int_of).map_err(|e| rt::at_node(2, e))?;
                if ALL {
                    f.set(Reg(1), Value::Int(r1));
                }
                // node 5: call "euc_gameplay::attributes::current", directly
                if ALL { f.charge()?; }
                let a0 = r0;
                let a1 = r1;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(5, rt::arg_failed("euc_gameplay::attributes::current", "entity", e)))?;
                let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(5, rt::arg_failed("euc_gameplay::attributes::current", "attribute", e)))?;
                let r4: f64 = f64::from(euc_gameplay::script_api::attributes::current(rt::lend(&*cx), a0, a1).map_err(|e| rt::at_node(5, rt::failed("euc_gameplay::attributes::current", e)))?);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                // node 14: set variable "current"
                f.charge()?;
                f.store_var(4, Value::Float(r4)).map_err(|e| rt::at_node(14, e))?;
                if !ALL { f.charge_over(5, &[(1, BlockId(5))])?; }
                // node 14: Copy
                if ALL { f.charge()?; }
                let r12: f64 = r4;
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 15.
                // node 1: variable "target"
                if ALL { f.charge()?; }
                let r0: Option<Entity> = f.var_as(0, rt::entity_of).map_err(|e| rt::at_node(1, e))?;
                if ALL {
                    f.set(Reg(0), Value::Entity(r0));
                }
                // node 2: variable "attribute"
                if ALL { f.charge()?; }
                let r1: i64 = f.var_as(1, rt::int_of).map_err(|e| rt::at_node(2, e))?;
                if ALL {
                    f.set(Reg(1), Value::Int(r1));
                }
                // node 6: call "euc_gameplay::attributes::base", directly
                if ALL { f.charge()?; }
                let a0 = r0;
                let a1 = r1;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(6, rt::arg_failed("euc_gameplay::attributes::base", "entity", e)))?;
                let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(6, rt::arg_failed("euc_gameplay::attributes::base", "attribute", e)))?;
                let r5: f64 = f64::from(euc_gameplay::script_api::attributes::base(rt::lend(&*cx), a0, a1).map_err(|e| rt::at_node(6, rt::failed("euc_gameplay::attributes::base", e)))?);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                // node 15: set variable "base"
                f.charge()?;
                f.store_var(5, Value::Float(r5)).map_err(|e| rt::at_node(15, e))?;
                if !ALL { f.charge_end(2, BlockId(6))?; }
                // node 15: Copy
                if ALL { f.charge()?; }
                let r13: f64 = r5;
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            7 => {
                // Block 7, from node 16.
                // node 16: emit "read"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(16, e))?;
                f.end_block(BlockId(7));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
