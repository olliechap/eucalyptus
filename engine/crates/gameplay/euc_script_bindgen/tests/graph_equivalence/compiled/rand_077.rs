//! Graph `rand_077` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x027d8eeb5c72e978`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_077`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_077", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x027d8eeb5c72e978;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Bool(false),
            Value::Entity(None),
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(true),
        ])
        .variable("v0", PinType::Quat, Value::Quat(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }))
        .variable("v1", PinType::Quat, Value::Quat(Quat::IDENTITY))
        .variable("v2", PinType::Bool, Value::Bool(false))
        .host_items(&["probe::bump", "probe::id", "p.vec4", "probe::pick", "p.entity", "p.int"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(4, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(5)
        .block(6)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 5.
            // node 5: set variable "v2"
            f.charge()?;
            f.store_var(2, Value::Bool(true)).map_err(|e| rt::at_node(5, e))?;
            if !ALL { f.charge_over(3, &[(1, BlockId(0))])?; }
            // node 5: Copy
            if ALL { f.charge()?; }
            let r2: bool = true;
            if ALL {
                f.set(Reg(2), Value::Bool(r2));
            }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 6.
            // node 10: get "p.vec4"
            if ALL { f.charge()?; }
            let r7: Vec4 = rt::vec4_of(&f.host_value(2, PinType::Vec4).map_err(|e| rt::at_node(10, e))?);
            if ALL {
                f.set(Reg(7), Value::Vec4(r7));
            }
            // node 11: get "p.vec4"
            f.charge()?;
            let r8: Vec4 = rt::vec4_of(&f.host_value(2, PinType::Vec4).map_err(|e| rt::at_node(11, e))?);
            if ALL {
                f.set(Reg(8), Value::Vec4(r8));
            }
            if !ALL { f.charge_n(3)?; }
            // node 9: Vec4Dot
            if ALL { f.charge()?; }
            let r6: f64 = f64::from(r7.dot(r8));
            if ALL {
                f.set(Reg(6), Value::Float(r6));
            }
            // node 8: FloatRound
            if ALL { f.charge()?; }
            let r5: i64 = rt::round_to_int(r6);
            if ALL {
                f.set(Reg(5), Value::Int(r5));
            }
            // node 14: get "p.entity"
            if ALL { f.charge()?; }
            let r11: Option<Entity> = rt::entity_of(&f.host_value(4, PinType::Entity).map_err(|e| rt::at_node(14, e))?);
            if ALL {
                f.set(Reg(11), Value::Entity(r11));
            }
            // node 13: call "probe::pick", directly
            f.charge()?;
            let a0 = r11;
            let a1 = r11;
            f.direct_call();
            let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(13, rt::arg_failed("probe::pick", "b", e)))?;
            let r10: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
            if ALL {
                f.set(Reg(10), Value::Entity(r10));
            }
            if !ALL { f.charge_n(2)?; }
            // node 12: EntityValid
            if ALL { f.charge()?; }
            let r9: bool = matches!(Value::Entity(r10), Value::Entity(Some(_)));
            if ALL {
                f.set(Reg(9), Value::Bool(r9));
            }
            // node 7: call "probe::id", directly
            if ALL { f.charge()?; }
            let a0 = r5;
            let a1 = r9;
            f.direct_call();
            let r4: i64 = crate::probe::api::id(a0, a1);
            if ALL {
                f.set(Reg(4), Value::Int(r4));
            }
            if !ALL { f.charge_n(2)?; }
            // node 17: time
            if ALL { f.charge()?; }
            let r14: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(14), Value::Float(r14));
            }
            let r15: i64 = f.tick();
            if ALL {
                f.set(Reg(15), Value::Int(r15));
            }
            // node 19: get "p.entity"
            if ALL { f.charge()?; }
            let r17: Option<Entity> = rt::entity_of(&f.host_value(4, PinType::Entity).map_err(|e| rt::at_node(19, e))?);
            if ALL {
                f.set(Reg(17), Value::Entity(r17));
            }
            if !ALL { f.charge_n(2)?; }
            // node 18: EntityEq
            if ALL { f.charge()?; }
            let r16: bool = Value::Entity(r17) == Value::Entity(r11);
            if ALL {
                f.set(Reg(16), Value::Bool(r16));
            }
            // node 16: call "probe::id", directly
            if ALL { f.charge()?; }
            let a0 = r15;
            let a1 = r16;
            f.direct_call();
            let r13: i64 = crate::probe::api::id(a0, a1);
            if ALL {
                f.set(Reg(13), Value::Int(r13));
            }
            // node 21: get "p.int"
            f.charge()?;
            let r19: i64 = rt::int_of(&f.host_value(5, PinType::Int).map_err(|e| rt::at_node(21, e))?);
            if ALL {
                f.set(Reg(19), Value::Int(r19));
            }
            // node 22: get "p.int"
            f.charge()?;
            let r20: i64 = rt::int_of(&f.host_value(5, PinType::Int).map_err(|e| rt::at_node(22, e))?);
            if ALL {
                f.set(Reg(20), Value::Int(r20));
            }
            if !ALL { f.charge_n(3)?; }
            // node 20: IntMin
            if ALL { f.charge()?; }
            let r18: i64 = i64::min(r19, r20);
            if ALL {
                f.set(Reg(18), Value::Int(r18));
            }
            // node 15: IntRem
            if ALL { f.charge()?; }
            let r12: i64 = rt::int_rem(r13, r18);
            if ALL {
                f.set(Reg(12), Value::Int(r12));
            }
            // node 6: call "probe::bump", directly
            if ALL { f.charge()?; }
            let a0 = r4;
            let a1 = r12;
            let cx = f.direct_call();
            let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(6, rt::arg_failed("probe::bump", "by", e)))?;
            let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(6, rt::arg_failed("probe::bump", "tag", e)))?;
            let r3: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
            if ALL {
                f.set(Reg(3), Value::Int(r3));
            }
            f.end_block(BlockId(1));
            f.charge()?;
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
