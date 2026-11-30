//! Graph `rand_086` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x93c57bbc38e84c18`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_086`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_086", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x93c57bbc38e84c18;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec2(Vec2::new(-1.0, 0.0)),
        ])
        .variable("v0", PinType::Quat, Value::Quat(Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }))
        .variable("v1", PinType::Bool, Value::Bool(false))
        .variable("v2", PinType::Vec2, Value::Vec2(Vec2::new(2.0, -1.0)))
        .variable("v3", PinType::Bool, Value::Bool(true))
        .delay(4)
        .host_items(&["p.entity", "probe::pick", "p.vec4", "probe::scaled"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .delay_block(4, 0, Some(BlockId(1)))
        .block(5)
        .block(10)
        .block(15)
        .block(16)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::scaled".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 4.
                f.end_block(BlockId(0));
                f.charge()?;
                let f1_i = f.int(Reg(1));
                match f.delay(0, f1_i, Some(BlockId(1)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                if !ALL { f.charge_n(5)?; }
                // Block 1, from node 5.
                // node 9: variable "v2"
                if ALL { f.charge()?; }
                let r6: Vec2 = f.var_as(2, rt::vec2_of).map_err(|e| rt::at_node(9, e))?;
                if ALL {
                    f.set(Reg(6), Value::Vec2(r6));
                }
                // node 8: Vec2Sub
                if ALL { f.charge()?; }
                let r5: Vec2 = r6 - Vec2::new(-1.0, 0.0);
                if ALL {
                    f.set(Reg(5), Value::Vec2(r5));
                }
                // node 7: Vec2Length
                if ALL { f.charge()?; }
                let r4: f64 = f64::from(r5.length());
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                // node 6: Make Vec2
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let r3: Vec2 = Vec2::new(r4 as f32, f0_f as f32);
                if ALL {
                    f.set(Reg(3), Value::Vec2(r3));
                }
                // node 5: set variable "v2"
                if ALL { f.charge()?; }
                f.store_var(2, Value::Vec2(r3)).map_err(|e| rt::at_node(5, e))?;
                if !ALL { f.charge_over(3, &[(1, BlockId(1))])?; }
                // node 5: Copy
                if ALL { f.charge()?; }
                let r2: Vec2 = r3;
                if ALL {
                    f.set(Reg(2), Value::Vec2(r2));
                }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 10.
                // node 12: get "p.entity"
                if ALL { f.charge()?; }
                let r8: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(8), Value::Entity(r8));
                }
                // node 14: get "p.entity"
                f.charge()?;
                let r10: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(10), Value::Entity(r10));
                }
                // node 13: call "probe::pick", directly
                f.charge()?;
                let a0 = r8;
                let a1 = r10;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(13, rt::arg_failed("probe::pick", "b", e)))?;
                let r9: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(9), Value::Entity(r9));
                }
                // node 11: call "probe::pick", directly
                f.charge()?;
                let a0 = r8;
                let a1 = r9;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(11, rt::arg_failed("probe::pick", "b", e)))?;
                let r7: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(7), Value::Entity(r7));
                }
                // node 10: set "p.entity"
                f.charge()?;
                f.host_set(0, Value::Entity(r7)).map_err(|e| rt::at_node(10, e))?;
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 15.
                // node 12: get "p.entity"
                f.charge()?;
                let r8: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(8), Value::Entity(r8));
                }
                // node 14: get "p.entity"
                f.charge()?;
                let r10: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(10), Value::Entity(r10));
                }
                // node 13: call "probe::pick", directly
                f.charge()?;
                let a0 = r8;
                let a1 = r10;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(13, rt::arg_failed("probe::pick", "b", e)))?;
                let r9: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(9), Value::Entity(r9));
                }
                // node 15: set "p.entity"
                f.charge()?;
                f.host_set(0, Value::Entity(r9)).map_err(|e| rt::at_node(15, e))?;
                if !ALL { f.charge_over(4, &[(0, BlockId(3))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 16.
                // node 20: variable "v0"
                if ALL { f.charge()?; }
                let r17: Quat = f.var_as(0, rt::quat_of).map_err(|e| rt::at_node(20, e))?;
                if ALL {
                    f.set(Reg(17), Value::Quat(r17));
                }
                // node 19: Break Quat
                if ALL { f.charge()?; }
                let r13: f64 = f64::from(r17.x);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: f64 = f64::from(r17.y);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                let r15: f64 = f64::from(r17.z);
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                let r16: f64 = f64::from(r17.w);
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                // node 18: call "probe::scaled", directly
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let a0 = f1_i;
                let a1 = r15;
                let cx = f.direct_call();
                let a0 = rt::arg_i32(a0).map_err(|e| rt::at_node(18, rt::arg_failed("probe::scaled", "n", e)))?;
                let a1 = a1 as f32;
                let r12: f64 = f64::from(crate::probe::api::scaled(rt::lend(&*cx), a0, a1));
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                if !ALL { f.charge_n(4)?; }
                // node 21: time
                if ALL { f.charge()?; }
                let r18: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(18), Value::Float(r18));
                }
                let r19: i64 = f.tick();
                if ALL {
                    f.set(Reg(19), Value::Int(r19));
                }
                // node 22: time
                if ALL { f.charge()?; }
                let r20: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                let r21: i64 = f.tick();
                if ALL {
                    f.set(Reg(21), Value::Int(r21));
                }
                // node 17: Make Vec4
                if ALL { f.charge()?; }
                let r11: Vec4 = Vec4::new(r12 as f32, r12 as f32, r18 as f32, r20 as f32);
                if ALL {
                    f.set(Reg(11), Value::Vec4(r11));
                }
                // node 16: set "p.vec4"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Vec4(r11)).map_err(|e| rt::at_node(16, e))?;
                f.end_block(BlockId(4));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
