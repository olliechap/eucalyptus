//! Graph `fx_entities` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xd01033781f192a2b`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `fx_entities`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("fx_entities", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xd01033781f192a2b;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Entity(None),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
        ])
        .variable("last", PinType::Entity, Value::Entity(None))
        .host_items(&["fx.note", "probe::tag", "p.entity"])
        .entry(1, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(0)), &[Reg(0)])
        .entry(11, EntryEvent::TriggerExit { trigger: Some("t2".to_string()) }, Some(BlockId(5)), &[Reg(7)])
        .block(6)
        .block(7)
        .block(8)
        .block(9)
        .block(10)
        .block(16)
        .block(17)
        .block(18)
        .block(19)
        .block(20)
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 6.
                // node 6: set variable "last"
                f.charge()?;
                let f0_v = f.get(Reg(0));
                f.store_var(0, f0_v).map_err(|e| rt::at_node(6, e))?;
                if !ALL { f.charge_over(7, &[(1, BlockId(0)), (6, BlockId(1))])?; }
                // node 6: Copy
                if ALL { f.charge()?; }
                let f0_e = f.entity(Reg(0));
                let r5: Option<Entity> = f0_e;
                if ALL {
                    f.set(Reg(5), Value::Entity(r5));
                }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 7.
                // node 4: EntityValid
                if ALL { f.charge()?; }
                let r3: bool = matches!(f0_v, Value::Entity(Some(_)));
                if ALL {
                    f.set(Reg(3), Value::Bool(r3));
                }
                // node 2: variable "last"
                if ALL { f.charge()?; }
                let r1: Option<Entity> = f.var_as(0, rt::entity_of).map_err(|e| rt::at_node(2, e))?;
                if ALL {
                    f.set(Reg(1), Value::Entity(r1));
                }
                // node 3: EntityEq
                if ALL { f.charge()?; }
                let r2: bool = f0_v == Value::Entity(r1);
                if ALL {
                    f.set(Reg(2), Value::Bool(r2));
                }
                // node 5: BoolAnd
                if ALL { f.charge()?; }
                let r4: bool = r3 && r2;
                if ALL {
                    f.set(Reg(4), Value::Bool(r4));
                }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                if r4 { BlockId(2) } else { BlockId(3) }
            }
            2 => {
                // Block 2, from node 8.
                // node 8: call "fx.note"
                f.charge()?;
                let f0_v = f.get(Reg(0));
                f.host_call(0, &[f0_v, Value::Vec3(Vec3::ZERO)], None).map_err(|e| rt::at_node(8, e))?;
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 9.
                // node 9: call "probe::tag", directly
                f.charge()?;
                let f0_e = f.entity(Reg(0));
                let a0 = f0_e;
                let a1 = false;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(9, rt::arg_failed("probe::tag", "e", e)))?;
                let r6: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(6), Value::Entity(r6));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(3))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 10.
                // node 10: set "p.entity"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Entity(r6)).map_err(|e| rt::at_node(10, e))?;
                f.end_block(BlockId(4));
                f.charge()?;
                return Ok(None)
            }
            5 => {
                // Block 5, from node 16.
                // node 16: set variable "last"
                f.charge()?;
                let f7_v = f.get(Reg(7));
                f.store_var(0, f7_v).map_err(|e| rt::at_node(16, e))?;
                if !ALL { f.charge_over(7, &[(1, BlockId(5)), (6, BlockId(6))])?; }
                // node 16: Copy
                if ALL { f.charge()?; }
                let f7_e = f.entity(Reg(7));
                let r12: Option<Entity> = f7_e;
                if ALL {
                    f.set(Reg(12), Value::Entity(r12));
                }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 17.
                // node 14: EntityValid
                if ALL { f.charge()?; }
                let r10: bool = matches!(f7_v, Value::Entity(Some(_)));
                if ALL {
                    f.set(Reg(10), Value::Bool(r10));
                }
                // node 12: variable "last"
                if ALL { f.charge()?; }
                let r8: Option<Entity> = f.var_as(0, rt::entity_of).map_err(|e| rt::at_node(12, e))?;
                if ALL {
                    f.set(Reg(8), Value::Entity(r8));
                }
                // node 13: EntityEq
                if ALL { f.charge()?; }
                let r9: bool = f7_v == Value::Entity(r8);
                if ALL {
                    f.set(Reg(9), Value::Bool(r9));
                }
                // node 15: BoolAnd
                if ALL { f.charge()?; }
                let r11: bool = r10 && r9;
                if ALL {
                    f.set(Reg(11), Value::Bool(r11));
                }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                if r11 { BlockId(7) } else { BlockId(8) }
            }
            7 => {
                // Block 7, from node 18.
                // node 18: call "fx.note"
                f.charge()?;
                let f7_v = f.get(Reg(7));
                f.host_call(0, &[f7_v, Value::Vec3(Vec3::ZERO)], None).map_err(|e| rt::at_node(18, e))?;
                f.end_block(BlockId(7));
                f.charge()?;
                return Ok(None)
            }
            8 => {
                // Block 8, from node 19.
                // node 19: call "probe::tag", directly
                f.charge()?;
                let f7_e = f.entity(Reg(7));
                let a0 = f7_e;
                let a1 = false;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(19, rt::arg_failed("probe::tag", "e", e)))?;
                let r13: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(13), Value::Entity(r13));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(8))])?; }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                // Block 9, from node 20.
                // node 20: set "p.entity"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Entity(r13)).map_err(|e| rt::at_node(20, e))?;
                f.end_block(BlockId(9));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
