//! Graph `rand_153` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xcf366366ce1e6bd9`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_153`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_153", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xcf366366ce1e6bd9;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
        ])
        .variable("v0", PinType::Entity, Value::Entity(None))
        .variable("v1", PinType::Float, Value::Float(-3.75))
        .variable("v2", PinType::Float, Value::Float(-42.125))
        .delay(8)
        .host_items(&["probe::poke", "probe::twice", "p.int"])
        .events(&["e0", "e1"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(3)), &[])
        .block(4)
        .block(5)
        .block(6)
        .block(7)
        .delay_block(8, 0, Some(BlockId(5)))
        .block(10)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 4.
                // node 4: emit "e0"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(4, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 5.
                // node 5: emit "e1"
                if ALL { f.charge()?; }
                f.emit(1).map_err(|e| rt::at_node(5, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 6.
                // node 6: call "probe::poke", directly
                if ALL { f.charge()?; }
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 7.
                // node 7: call "probe::twice"
                f.charge()?;
                let r2: i64 = rt::int_of(&f.host_call_value(1, &[], PinType::Int).map_err(|e| rt::at_node(7, e))?);
                if ALL {
                    f.set(Reg(2), Value::Int(r2));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(3))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 8.
                // node 9: get "p.int"
                if ALL { f.charge()?; }
                let r3: i64 = rt::int_of(&f.host_value(2, PinType::Int).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                f.end_block(BlockId(4));
                f.charge()?;
                match f.delay(0, r3, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                if !ALL { f.charge_end(7, BlockId(5))?; }
                // Block 5, from node 10.
                // node 14: variable "v2"
                if ALL { f.charge()?; }
                let r7: f64 = f.var_as(2, rt::float_of).map_err(|e| rt::at_node(14, e))?;
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                // node 13: Lt
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let r6: bool = r7 < f0_f;
                if ALL {
                    f.set(Reg(6), Value::Bool(r6));
                }
                // node 12: BoolXor
                if ALL { f.charge()?; }
                let r5: bool = r6 ^ false;
                if ALL {
                    f.set(Reg(5), Value::Bool(r5));
                }
                // node 16: BoolXor
                if ALL { f.charge()?; }
                let r9: bool = false ^ r5;
                if ALL {
                    f.set(Reg(9), Value::Bool(r9));
                }
                // node 15: BoolAnd
                if ALL { f.charge()?; }
                let r8: bool = r6 && r9;
                if ALL {
                    f.set(Reg(8), Value::Bool(r8));
                }
                // node 11: BoolOr
                if ALL { f.charge()?; }
                let r4: bool = r5 || r8;
                if ALL {
                    f.set(Reg(4), Value::Bool(r4));
                }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                if r4 { return Ok(None) } else { return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
