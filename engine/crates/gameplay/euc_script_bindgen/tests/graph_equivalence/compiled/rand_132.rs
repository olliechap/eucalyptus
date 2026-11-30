//! Graph `rand_132` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xc1a5b691b5a86375`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_132`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_132", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xc1a5b691b5a86375;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Transform(Transform::IDENTITY),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Vec4(Vec4::ZERO),
            Value::Float(1.0),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::new(0.0, 1.0, 1.0, 0.0)))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::new(0.0, 1.0, -1.0)))
        .variable("v2", PinType::Int, Value::Int(2))
        .delay(9)
        .delay(15)
        .host_items(&["p.vec3", "p.entity", "probe::pick", "fx.wrong", "p.transform", "fx.fail", "probe::twice", "p.bool", "p.float", "p.quat"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, Some(BlockId(2)), &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: Some("t1".to_string()) }, Some(BlockId(6)), &[Reg(3)])
        .entry(5, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(10)), &[])
        .block(6)
        .block(8)
        .delay_block(9, 0, Some(BlockId(3)))
        .block(10)
        .block(11)
        .delay_block(15, 1, None)
        .block(16)
        .block(17)
        .block(19)
        .block(21)
        .block(22)
        .block(29)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 6.
                // node 7: get "p.vec3"
                f.charge()?;
                let r5: Vec3 = rt::vec3_of(&f.host_value(0, PinType::Vec3).map_err(|e| rt::at_node(7, e))?);
                if ALL {
                    f.set(Reg(5), Value::Vec3(r5));
                }
                // node 6: set variable "v1"
                f.charge()?;
                f.store_var(1, Value::Vec3(r5)).map_err(|e| rt::at_node(6, e))?;
                if !ALL { f.charge_over(3, &[(1, BlockId(0))])?; }
                // node 6: Copy
                if ALL { f.charge()?; }
                let r4: Vec3 = r5;
                if ALL {
                    f.set(Reg(4), Value::Vec3(r4));
                }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 8.
                // node 8: emit "e0"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(8, e))?;
                f.end_block(BlockId(1));
                f.charge()?;
                BlockId(0)
            }
            2 => {
                // Block 2, from node 9.
                f.end_block(BlockId(2));
                f.charge()?;
                let f1_i = f.int(Reg(1));
                match f.delay(0, f1_i, Some(BlockId(3)))? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 10.
                // node 10: set variable "v0"
                f.charge()?;
                f.store_var(0, Value::Vec4(Vec4::ZERO)).map_err(|e| rt::at_node(10, e))?;
                if !ALL { f.charge_over(3, &[(1, BlockId(3))])?; }
                // node 10: Copy
                if ALL { f.charge()?; }
                let r6: Vec4 = Vec4::ZERO;
                if ALL {
                    f.set(Reg(6), Value::Vec4(r6));
                }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 11.
                // node 13: get "p.entity"
                if ALL { f.charge()?; }
                let r8: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(8), Value::Entity(r8));
                }
                // node 14: call "probe::pick", directly
                f.charge()?;
                let f3_e = f.entity(Reg(3));
                let a0 = f3_e;
                let a1 = f3_e;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(14, rt::arg_failed("probe::pick", "b", e)))?;
                let r9: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(9), Value::Entity(r9));
                }
                // node 12: call "probe::pick", directly
                f.charge()?;
                let a0 = r8;
                let a1 = r9;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(12, rt::arg_failed("probe::pick", "b", e)))?;
                let r7: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(7), Value::Entity(r7));
                }
                // node 11: set "p.entity"
                f.charge()?;
                f.host_set(1, Value::Entity(r7)).map_err(|e| rt::at_node(11, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(4)), (1, BlockId(5))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 15.
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                match f.delay(1, f1_i, None)? { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 16.
                // node 16: call "fx.wrong"
                f.charge()?;
                let r10: f64 = rt::float_of(&f.host_call_value(3, &[Value::Float(1.0)], PinType::Float).map_err(|e| rt::at_node(16, e))?);
                f.set(Reg(10), Value::Float(r10));
                if !ALL { f.charge_over(2, &[(0, BlockId(6))])?; }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                // Block 7, from node 17.
                // node 18: get "p.transform"
                if ALL { f.charge()?; }
                let r11: Transform = rt::transform_of(&f.host_value(4, PinType::Transform).map_err(|e| rt::at_node(18, e))?);
                if ALL {
                    f.set(Reg(11), Value::Transform(r11));
                }
                // node 17: set "p.transform"
                f.charge()?;
                f.host_set(4, Value::Transform(r11)).map_err(|e| rt::at_node(17, e))?;
                if !ALL { f.charge_over(3, &[(0, BlockId(7))])?; }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 8, from node 19.
                // node 20: time
                if ALL { f.charge()?; }
                let r13: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: i64 = f.tick();
                if ALL {
                    f.set(Reg(14), Value::Int(r14));
                }
                // node 19: call "fx.fail"
                if ALL { f.charge()?; }
                let r12: i64 = rt::int_of(&f.host_call_value(5, &[Value::Int(r14)], PinType::Int).map_err(|e| rt::at_node(19, e))?);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(8))])?; }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                // Block 9, from node 21.
                // node 21: call "probe::twice"
                if ALL { f.charge()?; }
                let r15: i64 = rt::int_of(&f.host_call_value(6, &[], PinType::Int).map_err(|e| rt::at_node(21, e))?);
                f.set(Reg(15), Value::Int(r15));
                f.end_block(BlockId(9));
                f.charge()?;
                return Ok(None)
            }
            10 => {
                if !ALL { f.charge_n(4)?; }
                // Block 10, from node 22.
                // node 26: time
                if ALL { f.charge()?; }
                let r19: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                let r20: i64 = f.tick();
                if ALL {
                    f.set(Reg(20), Value::Int(r20));
                }
                // node 25: Int to Float
                if ALL { f.charge()?; }
                let f15_f = f.float(Reg(15));
                let r28: f64 = f15_f;
                if ALL {
                    f.set(Reg(28), Value::Float(r28));
                }
                // node 25: Ne
                if ALL { f.charge()?; }
                let r18: bool = r19 != r28;
                if ALL {
                    f.set(Reg(18), Value::Bool(r18));
                }
                // node 28: get "p.float"
                if ALL { f.charge()?; }
                let r22: f64 = rt::float_of(&f.host_value(8, PinType::Float).map_err(|e| rt::at_node(28, e))?);
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                if !ALL { f.charge_n(4)?; }
                // node 27: Ne
                if ALL { f.charge()?; }
                let f10_f = f.float(Reg(10));
                let r21: bool = f10_f != r22;
                if ALL {
                    f.set(Reg(21), Value::Bool(r21));
                }
                // node 24: BoolOr
                if ALL { f.charge()?; }
                let r17: bool = r18 || r21;
                if ALL {
                    f.set(Reg(17), Value::Bool(r17));
                }
                // node 23: BoolNot
                if ALL { f.charge()?; }
                let r16: bool = !r17;
                if ALL {
                    f.set(Reg(16), Value::Bool(r16));
                }
                // node 22: set "p.bool"
                if ALL { f.charge()?; }
                f.host_set(7, Value::Bool(r16)).map_err(|e| rt::at_node(22, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(10))])?; }
                f.end_block(BlockId(10));
                if ALL { f.charge()?; }
                // Block 11, from node 29.
                // node 32: get "p.quat"
                if ALL { f.charge()?; }
                let r25: Quat = rt::quat_of(&f.host_value(9, PinType::Quat).map_err(|e| rt::at_node(32, e))?);
                if ALL {
                    f.set(Reg(25), Value::Quat(r25));
                }
                if !ALL { f.charge_n(4)?; }
                // node 31: Int to Float
                if ALL { f.charge()?; }
                let r29: f64 = f15_f;
                if ALL {
                    f.set(Reg(29), Value::Float(r29));
                }
                // node 31: QuatSlerp
                if ALL { f.charge()?; }
                let r24: Quat = r25.slerp(r25, r29 as f32);
                if ALL {
                    f.set(Reg(24), Value::Quat(r24));
                }
                // node 30: QuatInverse
                if ALL { f.charge()?; }
                let r23: Quat = r24.inverse();
                if ALL {
                    f.set(Reg(23), Value::Quat(r23));
                }
                // node 29: set "p.quat"
                if ALL { f.charge()?; }
                f.host_set(9, Value::Quat(r23)).map_err(|e| rt::at_node(29, e))?;
                f.end_block(BlockId(11));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
