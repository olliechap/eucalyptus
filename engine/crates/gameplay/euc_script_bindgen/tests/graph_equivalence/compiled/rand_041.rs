//! Graph `rand_041` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x88327d40b419174f`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_041`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_041", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x88327d40b419174f;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec4(Vec4::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Entity(None),
            Value::Int(0),
        ])
        .variable("v0", PinType::Entity, Value::Entity(None))
        .variable("v1", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(0.125, 0.125, 0.5), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(-1.0, -1.0, 1.0) }))
        .do_once(5, false)
        .host_items(&["p.vec3", "p.float", "fx.count", "probe::poke", "p.vec4", "p.int", "probe::id"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(5)), &[Reg(0)])
        .entry(3, EntryEvent::TriggerExit { trigger: Some("t2".to_string()) }, None, &[Reg(1)])
        .entry(4, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(5)
        .block(5)
        .block(6)
        .block(16)
        .block(17)
        .block(18)
        .block(20)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 5.
                f.end_block(BlockId(0));
                f.charge()?;
                match f.do_once(0, false, Some(BlockId(2)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 5.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.do_once(0, true, Some(BlockId(2)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 6.
                // node 10: get "p.vec3"
                f.charge()?;
                let r7: Vec3 = rt::vec3_of(&f.host_value(0, PinType::Vec3).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(7), Value::Vec3(r7));
                }
                if !ALL { f.charge_n(2)?; }
                // node 9: BreakVec3
                if ALL { f.charge()?; }
                let r4: f64 = f64::from(r7.x);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                let r5: f64 = f64::from(r7.y);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                let r6: f64 = f64::from(r7.z);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                // node 12: get "p.float"
                if ALL { f.charge()?; }
                let r9: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                if !ALL { f.charge_n(4)?; }
                // node 13: time
                if ALL { f.charge()?; }
                let r10: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(10), Value::Float(r10));
                }
                let r11: i64 = f.tick();
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 11: FloatLerp
                if ALL { f.charge()?; }
                let r8: f64 = rt::float_lerp(r9, r9, r10);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                // node 8: Le
                if ALL { f.charge()?; }
                let r3: bool = r4 <= r8;
                if ALL {
                    f.set(Reg(3), Value::Bool(r3));
                }
                // node 15: get "p.float"
                if ALL { f.charge()?; }
                let r13: f64 = rt::float_of(&f.host_value(1, PinType::Float).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                if !ALL { f.charge_end(3, BlockId(2))?; }
                // node 14: Ge
                if ALL { f.charge()?; }
                let r12: bool = r13 >= r6;
                if ALL {
                    f.set(Reg(12), Value::Bool(r12));
                }
                // node 7: BoolOr
                if ALL { f.charge()?; }
                let r2: bool = r3 || r12;
                if ALL {
                    f.set(Reg(2), Value::Bool(r2));
                }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                if r2 { BlockId(3) } else { BlockId(4) }
            }
            3 => {
                // Block 3, from node 16.
                // node 16: call "fx.count"
                f.charge()?;
                let r14: i64 = rt::int_of(&f.host_call_value(2, &[], PinType::Int).map_err(|e| rt::at_node(16, e))?);
                f.set(Reg(14), Value::Int(r14));
                f.end_block(BlockId(3));
                f.charge()?;
                return Ok(None)
            }
            4 => {
                // Block 4, from node 17.
                // node 17: call "probe::poke", directly
                f.charge()?;
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                f.end_block(BlockId(4));
                f.charge()?;
                return Ok(None)
            }
            5 => {
                // Block 5, from node 18.
                // node 19: get "p.vec4"
                f.charge()?;
                let r15: Vec4 = rt::vec4_of(&f.host_value(4, PinType::Vec4).map_err(|e| rt::at_node(19, e))?);
                if ALL {
                    f.set(Reg(15), Value::Vec4(r15));
                }
                // node 18: set "p.vec4"
                f.charge()?;
                f.host_set(4, Value::Vec4(r15)).map_err(|e| rt::at_node(18, e))?;
                if !ALL { f.charge_over(6, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 20.
                // node 22: IntAdd
                if ALL { f.charge()?; }
                let f14_i = f.int(Reg(14));
                let r17: i64 = i64::wrapping_add(0, f14_i);
                if ALL {
                    f.set(Reg(17), Value::Int(r17));
                }
                // node 24: time
                if ALL { f.charge()?; }
                let r19: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                let r20: i64 = f.tick();
                if ALL {
                    f.set(Reg(20), Value::Int(r20));
                }
                // node 26: variable "v0"
                if ALL { f.charge()?; }
                let r22: Option<Entity> = f.var_as(0, rt::entity_of).map_err(|e| rt::at_node(26, e))?;
                if ALL {
                    f.set(Reg(22), Value::Entity(r22));
                }
                // node 25: EntityValid
                if ALL { f.charge()?; }
                let r21: bool = matches!(Value::Entity(r22), Value::Entity(Some(_)));
                if ALL {
                    f.set(Reg(21), Value::Bool(r21));
                }
                // node 23: call "probe::id", directly
                if ALL { f.charge()?; }
                let a0 = r20;
                let a1 = r21;
                f.direct_call();
                let r18: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(18), Value::Int(r18));
                }
                if !ALL { f.charge_n(2)?; }
                // node 21: IntMax
                if ALL { f.charge()?; }
                let r16: i64 = i64::max(r17, r18);
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                // node 20: set "p.int"
                if ALL { f.charge()?; }
                f.host_set(5, Value::Int(r16)).map_err(|e| rt::at_node(20, e))?;
                f.end_block(BlockId(6));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
