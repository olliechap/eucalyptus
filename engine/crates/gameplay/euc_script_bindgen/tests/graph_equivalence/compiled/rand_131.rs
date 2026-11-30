//! Graph `rand_131` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xc48dd62219c32b49`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_131`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_131", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xc48dd62219c32b49;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec4(Vec4::new(2.0, 0.125, 2.0, -3.25)),
            Value::Int(-5),
        ])
        .variable("v0", PinType::Vec2, Value::Vec2(Vec2::new(1.0, 1.0)))
        .variable("v1", PinType::Entity, Value::Entity(None))
        .variable("v2", PinType::Float, Value::Float(-42.125))
        .variable("v3", PinType::Entity, Value::Entity(None))
        .host_items(&["p.bool", "p.vec4", "p.vec2", "p.float", "probe::tag", "probe::weigh", "p.int"])
        .events(&["e1"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(4)
        .block(5)
        .block(15)
        .block(25)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
        .capability(HostCapability::CallFunction("probe::weigh".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 4.
            // node 4: emit "e1"
            f.charge()?;
            f.emit(0).map_err(|e| rt::at_node(4, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 5.
            // node 9: get "p.vec4"
            if ALL { f.charge()?; }
            let r5: Vec4 = rt::vec4_of(&f.host_value(1, PinType::Vec4).map_err(|e| rt::at_node(9, e))?);
            if ALL {
                f.set(Reg(5), Value::Vec4(r5));
            }
            if !ALL { f.charge_n(4)?; }
            // node 8: Vec4Dot
            if ALL { f.charge()?; }
            let r4: f64 = f64::from(Vec4::new(2.0, 0.125, 2.0, -3.25).dot(r5));
            if ALL {
                f.set(Reg(4), Value::Float(r4));
            }
            // node 7: Lt
            if ALL { f.charge()?; }
            let f0_f = f.float(Reg(0));
            let r3: bool = r4 < f0_f;
            if ALL {
                f.set(Reg(3), Value::Bool(r3));
            }
            // node 12: variable "v0"
            if ALL { f.charge()?; }
            let r8: Vec2 = f.var_as(0, rt::vec2_of).map_err(|e| rt::at_node(12, e))?;
            if ALL {
                f.set(Reg(8), Value::Vec2(r8));
            }
            // node 13: get "p.vec2"
            if ALL { f.charge()?; }
            let r9: Vec2 = rt::vec2_of(&f.host_value(2, PinType::Vec2).map_err(|e| rt::at_node(13, e))?);
            if ALL {
                f.set(Reg(9), Value::Vec2(r9));
            }
            if !ALL { f.charge_n(2)?; }
            // node 11: Vec2Dot
            if ALL { f.charge()?; }
            let r7: f64 = f64::from(r8.dot(r9));
            if ALL {
                f.set(Reg(7), Value::Float(r7));
            }
            // node 14: get "p.float"
            if ALL { f.charge()?; }
            let r10: f64 = rt::float_of(&f.host_value(3, PinType::Float).map_err(|e| rt::at_node(14, e))?);
            if ALL {
                f.set(Reg(10), Value::Float(r10));
            }
            if !ALL { f.charge_n(3)?; }
            // node 10: Ge
            if ALL { f.charge()?; }
            let r6: bool = r7 >= r10;
            if ALL {
                f.set(Reg(6), Value::Bool(r6));
            }
            // node 6: BoolXor
            if ALL { f.charge()?; }
            let r2: bool = r3 ^ r6;
            if ALL {
                f.set(Reg(2), Value::Bool(r2));
            }
            // node 5: set "p.bool"
            if ALL { f.charge()?; }
            f.host_set(0, Value::Bool(r2)).map_err(|e| rt::at_node(5, e))?;
            if !ALL { f.charge_over(7, &[(0, BlockId(1))])?; }
            f.end_block(BlockId(1));
            if ALL { f.charge()?; }
            // Block 2, from node 15.
            // node 16: variable "v1"
            if ALL { f.charge()?; }
            let r12: Option<Entity> = f.var_as(1, rt::entity_of).map_err(|e| rt::at_node(16, e))?;
            if ALL {
                f.set(Reg(12), Value::Entity(r12));
            }
            // node 18: variable "v2"
            if ALL { f.charge()?; }
            let r14: f64 = f.var_as(2, rt::float_of).map_err(|e| rt::at_node(18, e))?;
            if ALL {
                f.set(Reg(14), Value::Float(r14));
            }
            // node 21: variable "v2"
            if ALL { f.charge()?; }
            let r17: f64 = f.var_as(2, rt::float_of).map_err(|e| rt::at_node(21, e))?;
            if ALL {
                f.set(Reg(17), Value::Float(r17));
            }
            // node 22: variable "v2"
            if ALL { f.charge()?; }
            let r18: f64 = f.var_as(2, rt::float_of).map_err(|e| rt::at_node(22, e))?;
            if ALL {
                f.set(Reg(18), Value::Float(r18));
            }
            // node 20: FloatMin
            if ALL { f.charge()?; }
            let r16: f64 = rt::float_min(r17, r18);
            if ALL {
                f.set(Reg(16), Value::Float(r16));
            }
            // node 24: get "p.int"
            if ALL { f.charge()?; }
            let r20: i64 = rt::int_of(&f.host_value(6, PinType::Int).map_err(|e| rt::at_node(24, e))?);
            if ALL {
                f.set(Reg(20), Value::Int(r20));
            }
            if !ALL { f.charge_n(2)?; }
            // node 23: IntMax
            if ALL { f.charge()?; }
            let r19: i64 = i64::max(r20, -5);
            if ALL {
                f.set(Reg(19), Value::Int(r19));
            }
            // node 19: call "probe::weigh", directly
            if ALL { f.charge()?; }
            let a0 = r16;
            let a1 = r19;
            let cx = f.direct_call();
            let a1 = rt::arg_u32(a1).map_err(|e| rt::at_node(19, rt::arg_failed("probe::weigh", "y", e)))?;
            let r15: f64 = crate::probe::api::weigh(a0, rt::lend(&*cx), a1, rt::lend(&*cx));
            if ALL {
                f.set(Reg(15), Value::Float(r15));
            }
            if !ALL { f.charge_n(2)?; }
            // node 17: Le
            if ALL { f.charge()?; }
            let r13: bool = r14 <= r15;
            if ALL {
                f.set(Reg(13), Value::Bool(r13));
            }
            // node 15: call "probe::tag", directly
            if ALL { f.charge()?; }
            let a0 = r12;
            let a1 = r13;
            let cx = f.direct_call();
            let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(15, rt::arg_failed("probe::tag", "e", e)))?;
            let r11: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
            if ALL {
                f.set(Reg(11), Value::Entity(r11));
            }
            if !ALL { f.charge_over(2, &[(0, BlockId(2))])?; }
            f.end_block(BlockId(2));
            if ALL { f.charge()?; }
            // Block 3, from node 25.
            // node 25: set variable "v1"
            if ALL { f.charge()?; }
            f.store_var(1, Value::Entity(r11)).map_err(|e| rt::at_node(25, e))?;
            if !ALL { f.charge_end(2, BlockId(3))?; }
            // node 25: Copy
            if ALL { f.charge()?; }
            let r21: Option<Entity> = r11;
            if ALL {
                f.set(Reg(21), Value::Entity(r21));
            }
            f.end_block(BlockId(3));
            if ALL { f.charge()?; }
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
