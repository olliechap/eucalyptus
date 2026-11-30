//! Graph `rand_056` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x0ff00939e09efa7d`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_056`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_056", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x0ff00939e09efa7d;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Int(0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Entity(None),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(true),
            Value::Float(0.0),
            Value::Float(0.5),
            Value::Vec3(Vec3::new(-1.0, 0.5, 0.0)),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Int, Value::Int(0))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::new(-3.25, 0.125, 1.0)))
        .host_items(&["fx.count", "probe::poke", "probe::pick", "p.entity", "fx.wrong", "p.float", "p.vec4"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .entry(6, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(7)
        .block(8)
        .block(9)
        .block(14)
        .block(20)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 7.
            // node 7: call "fx.count"
            f.charge()?;
            let r3: i64 = rt::int_of(&f.host_call_value(0, &[], PinType::Int).map_err(|e| rt::at_node(7, e))?);
            if ALL {
                f.set(Reg(3), Value::Int(r3));
            }
            if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 8.
            // node 8: call "probe::poke", directly
            if ALL { f.charge()?; }
            let cx = f.direct_call();
            crate::probe::api::poke(rt::lend_mut(cx));
            if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
            f.end_block(BlockId(1));
            if ALL { f.charge()?; }
            // Block 2, from node 9.
            // node 13: get "p.entity"
            if ALL { f.charge()?; }
            let r7: Option<Entity> = rt::entity_of(&f.host_value(3, PinType::Entity).map_err(|e| rt::at_node(13, e))?);
            if ALL {
                f.set(Reg(7), Value::Entity(r7));
            }
            // node 12: call "probe::pick", directly
            f.charge()?;
            let f2_e = f.entity(Reg(2));
            let a0 = f2_e;
            let a1 = r7;
            f.direct_call();
            let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(12, rt::arg_failed("probe::pick", "b", e)))?;
            let r6: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
            if ALL {
                f.set(Reg(6), Value::Entity(r6));
            }
            if !ALL { f.charge_end(3, BlockId(2))?; }
            // node 11: EntityValid
            if ALL { f.charge()?; }
            let r5: bool = matches!(Value::Entity(r6), Value::Entity(Some(_)));
            if ALL {
                f.set(Reg(5), Value::Bool(r5));
            }
            // node 10: BoolXor
            if ALL { f.charge()?; }
            let r4: bool = r5 ^ true;
            if ALL {
                f.set(Reg(4), Value::Bool(r4));
            }
            f.end_block(BlockId(2));
            if ALL { f.charge()?; }
            if r4 { return Ok(None) } else { return Ok(None) }
        }
        3 => {
            // Block 3, from node 14.
            // node 18: get "p.float"
            f.charge()?;
            let r13: f64 = rt::float_of(&f.host_value(5, PinType::Float).map_err(|e| rt::at_node(18, e))?);
            if ALL {
                f.set(Reg(13), Value::Float(r13));
            }
            if !ALL { f.charge_n(6)?; }
            // node 19: variable "v0"
            if ALL { f.charge()?; }
            let r14: i64 = f.var_as(0, rt::int_of).map_err(|e| rt::at_node(19, e))?;
            if ALL {
                f.set(Reg(14), Value::Int(r14));
            }
            // node 17: Int to Float
            if ALL { f.charge()?; }
            let r25: f64 = rt::widen(r14);
            if ALL {
                f.set(Reg(25), Value::Float(r25));
            }
            // node 17: Make Vec2
            if ALL { f.charge()?; }
            let r12: Vec2 = Vec2::new(r13 as f32, r25 as f32);
            if ALL {
                f.set(Reg(12), Value::Vec2(r12));
            }
            // node 16: Break Vec2
            if ALL { f.charge()?; }
            let r10: f64 = f64::from(r12.x);
            if ALL {
                f.set(Reg(10), Value::Float(r10));
            }
            let r11: f64 = f64::from(r12.y);
            if ALL {
                f.set(Reg(11), Value::Float(r11));
            }
            // node 15: FloatSub
            if ALL { f.charge()?; }
            let r9: f64 = rt::float_sub(r10, 0.5);
            if ALL {
                f.set(Reg(9), Value::Float(r9));
            }
            // node 14: call "fx.wrong"
            if ALL { f.charge()?; }
            let r8: f64 = rt::float_of(&f.host_call_value(4, &[Value::Float(r9)], PinType::Float).map_err(|e| rt::at_node(14, e))?);
            if ALL {
                f.set(Reg(8), Value::Float(r8));
            }
            if !ALL { f.charge_over(11, &[(0, BlockId(3))])?; }
            f.end_block(BlockId(3));
            if ALL { f.charge()?; }
            // Block 4, from node 20.
            // node 24: time
            if ALL { f.charge()?; }
            let r18: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(18), Value::Float(r18));
            }
            let r19: i64 = f.tick();
            if ALL {
                f.set(Reg(19), Value::Int(r19));
            }
            // node 23: Vec3Scale
            if ALL { f.charge()?; }
            let r17: Vec3 = Vec3::new(-1.0, 0.5, 0.0) * r18 as f32;
            if ALL {
                f.set(Reg(17), Value::Vec3(r17));
            }
            // node 22: Vec3Length
            if ALL { f.charge()?; }
            let r16: f64 = f64::from(r17.length());
            if ALL {
                f.set(Reg(16), Value::Float(r16));
            }
            // node 25: IntMul
            if ALL { f.charge()?; }
            let r20: i64 = i64::wrapping_mul(r19, 0);
            if ALL {
                f.set(Reg(20), Value::Int(r20));
            }
            // node 21: Int to Float
            if ALL { f.charge()?; }
            let r29: f64 = rt::widen(r20);
            if ALL {
                f.set(Reg(29), Value::Float(r29));
            }
            // node 26: variable "v0"
            if ALL { f.charge()?; }
            let r21: i64 = f.var_as(0, rt::int_of).map_err(|e| rt::at_node(26, e))?;
            if ALL {
                f.set(Reg(21), Value::Int(r21));
            }
            // node 21: Int to Float
            if ALL { f.charge()?; }
            let r30: f64 = rt::widen(r21);
            if ALL {
                f.set(Reg(30), Value::Float(r30));
            }
            // node 27: time
            if ALL { f.charge()?; }
            let r22: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(22), Value::Float(r22));
            }
            let r23: i64 = f.tick();
            if ALL {
                f.set(Reg(23), Value::Int(r23));
            }
            // node 21: Make Vec4
            if ALL { f.charge()?; }
            let r15: Vec4 = Vec4::new(r16 as f32, r29 as f32, r30 as f32, r22 as f32);
            if ALL {
                f.set(Reg(15), Value::Vec4(r15));
            }
            // node 20: set "p.vec4"
            if ALL { f.charge()?; }
            f.host_set(6, Value::Vec4(r15)).map_err(|e| rt::at_node(20, e))?;
            f.end_block(BlockId(4));
            f.charge()?;
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
