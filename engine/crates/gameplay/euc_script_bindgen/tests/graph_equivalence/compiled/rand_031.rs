//! Graph `rand_031` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xa13560ab05813dc2`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_031`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_031", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xa13560ab05813dc2;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(true),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Float, Value::Float(-42.125))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::new(0.5, 10.0, -3.25)))
        .variable("v2", PinType::Quat, Value::Quat(Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 }))
        .variable("v3", PinType::Quat, Value::Quat(Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 }))
        .delay(11)
        .host_items(&["probe::tag", "p.entity", "p.quat", "p.int", "p.float", "p.vec4", "p.vec2", "p.vec3"])
        .events(&["e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(7)), &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(8)), &[])
        .block(5)
        .block(7)
        .block(8)
        .block(9)
        .delay_block(11, 0, Some(BlockId(5)))
        .block(18)
        .block(19)
        .block(26)
        .block(27)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 5.
                // node 6: get "p.entity"
                f.charge()?;
                let r4: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(6, e))?);
                if ALL {
                    f.set(Reg(4), Value::Entity(r4));
                }
                // node 5: call "probe::tag", directly
                f.charge()?;
                let a0 = r4;
                let a1 = true;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(5, rt::arg_failed("probe::tag", "e", e)))?;
                let r3: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(3), Value::Entity(r3));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 7.
                // node 7: emit "e0"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(7, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 8.
                // node 8: set variable "v3"
                if ALL { f.charge()?; }
                f.store_var(3, Value::Quat(Quat::IDENTITY)).map_err(|e| rt::at_node(8, e))?;
                if !ALL { f.charge_end(2, BlockId(2))?; }
                // node 8: Copy
                if ALL { f.charge()?; }
                let r5: Quat = Quat::IDENTITY;
                if ALL {
                    f.set(Reg(5), Value::Quat(r5));
                }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            3 => {
                if !ALL { f.charge_n(2)?; }
                // Block 3, from node 9.
                // node 10: variable "v3"
                if ALL { f.charge()?; }
                let r6: Quat = f.var_as(3, rt::quat_of).map_err(|e| rt::at_node(10, e))?;
                if ALL {
                    f.set(Reg(6), Value::Quat(r6));
                }
                // node 9: set "p.quat"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Quat(r6)).map_err(|e| rt::at_node(9, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(3))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 11.
                // node 13: get "p.int"
                if ALL { f.charge()?; }
                let r8: i64 = rt::int_of(&f.host_value(3, PinType::Int).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                if !ALL { f.charge_n(2)?; }
                // node 16: time
                if ALL { f.charge()?; }
                let r11: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                let r12: i64 = f.tick();
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 17: get "p.int"
                if ALL { f.charge()?; }
                let r13: i64 = rt::int_of(&f.host_value(3, PinType::Int).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                if !ALL { f.charge_end(4, BlockId(4))?; }
                // node 15: IntAdd
                if ALL { f.charge()?; }
                let r10: i64 = i64::wrapping_add(r12, r13);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 14: IntMul
                if ALL { f.charge()?; }
                let r9: i64 = i64::wrapping_mul(r10, r8);
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                // node 12: IntMin
                if ALL { f.charge()?; }
                let r7: i64 = i64::min(r8, r9);
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                match f.delay(0, r7, Some(BlockId(5)))? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 18.
                // node 18: set variable "v2"
                f.charge()?;
                f.store_var(2, Value::Quat(Quat::IDENTITY)).map_err(|e| rt::at_node(18, e))?;
                if !ALL { f.charge_over(3, &[(1, BlockId(5))])?; }
                // node 18: Copy
                if ALL { f.charge()?; }
                let r14: Quat = Quat::IDENTITY;
                if ALL {
                    f.set(Reg(14), Value::Quat(r14));
                }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 19.
                // node 23: get "p.vec4"
                if ALL { f.charge()?; }
                let r23: Vec4 = rt::vec4_of(&f.host_value(5, PinType::Vec4).map_err(|e| rt::at_node(23, e))?);
                if ALL {
                    f.set(Reg(23), Value::Vec4(r23));
                }
                if !ALL { f.charge_n(2)?; }
                // node 22: Break Vec4
                if ALL { f.charge()?; }
                let r19: f64 = f64::from(r23.x);
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                let r20: f64 = f64::from(r23.y);
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                let r21: f64 = f64::from(r23.z);
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                let r22: f64 = f64::from(r23.w);
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                // node 17: get "p.int"
                if ALL { f.charge()?; }
                let r13: i64 = rt::int_of(&f.host_value(3, PinType::Int).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                if !ALL { f.charge_n(2)?; }
                // node 21: Int to Float
                if ALL { f.charge()?; }
                let r33: f64 = rt::widen(r13);
                if ALL {
                    f.set(Reg(33), Value::Float(r33));
                }
                // node 25: get "p.vec2"
                if ALL { f.charge()?; }
                let r26: Vec2 = rt::vec2_of(&f.host_value(6, PinType::Vec2).map_err(|e| rt::at_node(25, e))?);
                if ALL {
                    f.set(Reg(26), Value::Vec2(r26));
                }
                if !ALL { f.charge_n(4)?; }
                // node 24: Break Vec2
                if ALL { f.charge()?; }
                let r24: f64 = f64::from(r26.x);
                if ALL {
                    f.set(Reg(24), Value::Float(r24));
                }
                let r25: f64 = f64::from(r26.y);
                if ALL {
                    f.set(Reg(25), Value::Float(r25));
                }
                // node 21: MakeVec3
                if ALL { f.charge()?; }
                let r18: Vec3 = Vec3::new(r21 as f32, r33 as f32, r25 as f32);
                if ALL {
                    f.set(Reg(18), Value::Vec3(r18));
                }
                // node 20: BreakVec3
                if ALL { f.charge()?; }
                let r15: f64 = f64::from(r18.x);
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                let r16: f64 = f64::from(r18.y);
                if ALL {
                    f.set(Reg(16), Value::Float(r16));
                }
                let r17: f64 = f64::from(r18.z);
                if ALL {
                    f.set(Reg(17), Value::Float(r17));
                }
                // node 19: set "p.float"
                if ALL { f.charge()?; }
                f.host_set(4, Value::Float(r17)).map_err(|e| rt::at_node(19, e))?;
                f.end_block(BlockId(6));
                f.charge()?;
                BlockId(5)
            }
            7 => {
                // Block 7, from node 26.
                // node 26: emit "e0"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(26, e))?;
                f.end_block(BlockId(7));
                f.charge()?;
                return Ok(None)
            }
            8 => {
                // Block 8, from node 27.
                // node 29: get "p.vec3"
                f.charge()?;
                let r29: Vec3 = rt::vec3_of(&f.host_value(7, PinType::Vec3).map_err(|e| rt::at_node(29, e))?);
                if ALL {
                    f.set(Reg(29), Value::Vec3(r29));
                }
                if !ALL { f.charge_n(2)?; }
                // node 28: QuatFromEuler
                if ALL { f.charge()?; }
                let r28: Quat = rt::quat_from_euler(r29);
                if ALL {
                    f.set(Reg(28), Value::Quat(r28));
                }
                // node 27: set variable "v2"
                if ALL { f.charge()?; }
                f.store_var(2, Value::Quat(r28)).map_err(|e| rt::at_node(27, e))?;
                if !ALL { f.charge_end(2, BlockId(8))?; }
                // node 27: Copy
                if ALL { f.charge()?; }
                let r27: Quat = r28;
                if ALL {
                    f.set(Reg(27), Value::Quat(r27));
                }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
