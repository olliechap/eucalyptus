//! Graph `rand_040` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x067852f9d3502ce2`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_040`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_040", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x067852f9d3502ce2;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.5),
            Value::Int(1),
        ])
        .variable("v0", PinType::Int, Value::Int(1))
        .variable("v1", PinType::Quat, Value::Quat(Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }))
        .variable("v2", PinType::Entity, Value::Entity(None))
        .delay(3)
        .host_items(&["fx.note", "p.entity", "fx.pick", "p.vec3", "fx.count", "probe::bump", "probe::twice"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .delay_block(3, 0, Some(BlockId(1)))
        .block(5)
        .block(12)
        .block(13)
        .block(15)
        .block(16)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("fx.pick".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                if !ALL { f.charge_end(3, BlockId(0))?; }
                // Block 0, from node 3.
                // node 4: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r16: f64 = f1_f;
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                // node 4: FloatRound
                if ALL { f.charge()?; }
                let r2: i64 = rt::round_to_int(r16);
                if ALL {
                    f.set(Reg(2), Value::Int(r2));
                }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                match f.delay(0, r2, Some(BlockId(1)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 5.
                // node 6: get "p.entity"
                f.charge()?;
                let r3: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(6, e))?);
                if ALL {
                    f.set(Reg(3), Value::Entity(r3));
                }
                if !ALL { f.charge_n(4)?; }
                // node 10: variable "v1"
                if ALL { f.charge()?; }
                let r10: Quat = f.var_as(1, rt::quat_of).map_err(|e| rt::at_node(10, e))?;
                if ALL {
                    f.set(Reg(10), Value::Quat(r10));
                }
                // node 9: Break Quat
                if ALL { f.charge()?; }
                let r6: f64 = f64::from(r10.x);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: f64 = f64::from(r10.y);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: f64 = f64::from(r10.z);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                let r9: f64 = f64::from(r10.w);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                // node 8: Lt
                if ALL { f.charge()?; }
                let r5: bool = r8 < 0.5;
                if ALL {
                    f.set(Reg(5), Value::Bool(r5));
                }
                // node 11: get "p.vec3"
                if ALL { f.charge()?; }
                let r11: Vec3 = rt::vec3_of(&f.host_value(3, PinType::Vec3).map_err(|e| rt::at_node(11, e))?);
                if ALL {
                    f.set(Reg(11), Value::Vec3(r11));
                }
                // node 7: call "fx.pick"
                f.charge()?;
                let r4: Vec3 = rt::vec3_of(&f.host_call_value(2, &[Value::Bool(r5), Value::Vec3(r11), Value::Vec3(r11)], PinType::Vec3).map_err(|e| rt::at_node(7, e))?);
                if ALL {
                    f.set(Reg(4), Value::Vec3(r4));
                }
                // node 5: call "fx.note"
                f.charge()?;
                f.host_call(0, &[Value::Entity(r3), Value::Vec3(r4)], None).map_err(|e| rt::at_node(5, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 12.
                // node 12: call "fx.count"
                if ALL { f.charge()?; }
                let r12: i64 = rt::int_of(&f.host_call_value(4, &[], PinType::Int).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                if !ALL { f.charge_n(4)?; }
                // Block 3, from node 13.
                // node 10: variable "v1"
                if ALL { f.charge()?; }
                let r10: Quat = f.var_as(1, rt::quat_of).map_err(|e| rt::at_node(10, e))?;
                if ALL {
                    f.set(Reg(10), Value::Quat(r10));
                }
                // node 9: Break Quat
                if ALL { f.charge()?; }
                let r6: f64 = f64::from(r10.x);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: f64 = f64::from(r10.y);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                let r8: f64 = f64::from(r10.z);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                let r9: f64 = f64::from(r10.w);
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                // node 14: FloatFloor
                if ALL { f.charge()?; }
                let r14: i64 = rt::floor_to_int(r6);
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                // node 13: call "probe::bump", directly
                if ALL { f.charge()?; }
                let a0 = 1;
                let a1 = r14;
                let cx = f.direct_call();
                let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(13, rt::arg_failed("probe::bump", "by", e)))?;
                let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(13, rt::arg_failed("probe::bump", "tag", e)))?;
                let r13: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(3)), (1, BlockId(4))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 15.
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                match f.sequence_first(&[Some(BlockId(5)), None]) { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 16.
                // node 16: call "probe::twice"
                f.charge()?;
                let r15: i64 = rt::int_of(&f.host_call_value(6, &[], PinType::Int).map_err(|e| rt::at_node(16, e))?);
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                f.end_block(BlockId(5));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
