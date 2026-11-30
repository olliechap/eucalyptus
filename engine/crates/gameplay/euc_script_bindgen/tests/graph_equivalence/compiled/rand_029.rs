//! Graph `rand_029` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x925b83a0cdc86c03`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_029`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_029", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x925b83a0cdc86c03;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec4(Vec4::new(2.0, 1.0, -3.25, 0.125)),
            Value::Float(0.0),
            Value::Transform(Transform { translation: Vec3::new(0.125, 1.0, 10.0), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 2.0, -1.0) }),
            Value::Float(-42.125),
            Value::Vec4(Vec4::new(2.0, 1.0, -3.25, 0.125)),
            Value::Vec4(Vec4::ZERO),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::new(0.0, 2.0, 0.125, 0.125)))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::new(1.0, 0.5, 10.0)))
        .variable("v2", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(-1.0, 2.0, 0.5), rotation: Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }, scale: Vec3::new(1.0, 2.0, 0.5) }))
        .variable("v3", PinType::Quat, Value::Quat(Quat::IDENTITY))
        .host_items(&["p.vec3", "p.int", "p.float", "probe::tag", "p.entity"])
        .events(&["e2", "e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(1)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(7)), &[])
        .block(4)
        .block(5)
        .block(6)
        .block(7)
        .block(10)
        .block(11)
        .block(13)
        .block(15)
        .block(16)
        .block(20)
        .block(21)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 4.
                // node 4: set variable "v1"
                f.charge()?;
                f.store_var(1, Value::Vec3(Vec3::ZERO)).map_err(|e| rt::at_node(4, e))?;
                // node 4: Copy
                f.charge()?;
                let r2: Vec3 = Vec3::ZERO;
                f.set(Reg(2), Value::Vec3(r2));
                f.end_block(BlockId(0));
                f.charge()?;
                BlockId(0)
            }
            1 => {
                // Block 1, from node 5.
                // node 5: emit "e2"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(5, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 6.
                // node 6: set "p.vec3"
                if ALL { f.charge()?; }
                let f2_v = f.get(Reg(2));
                f.host_set(0, f2_v).map_err(|e| rt::at_node(6, e))?;
                if !ALL { f.charge_over(4, &[(0, BlockId(2)), (3, BlockId(3))])?; }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                // Block 3, from node 7.
                // node 9: Break Vec4
                if ALL { f.charge()?; }
                let r4: f64 = f64::from(Vec4::new(2.0, 1.0, -3.25, 0.125).x);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                let r5: f64 = f64::from(Vec4::new(2.0, 1.0, -3.25, 0.125).y);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                let r6: f64 = f64::from(Vec4::new(2.0, 1.0, -3.25, 0.125).z);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: f64 = f64::from(Vec4::new(2.0, 1.0, -3.25, 0.125).w);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                // node 8: Eq
                if ALL { f.charge()?; }
                let r3: bool = r7 == 0.0;
                if ALL {
                    f.set(Reg(3), Value::Bool(r3));
                }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                if r3 { BlockId(4) } else { BlockId(6) }
            }
            4 => {
                // Block 4, from node 10.
                // node 10: emit "e1"
                f.charge()?;
                f.emit(1).map_err(|e| rt::at_node(10, e))?;
                if !ALL { f.charge_over(3, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 11.
                // node 12: time
                if ALL { f.charge()?; }
                let r8: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                let r9: i64 = f.tick();
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                // node 11: set "p.int"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Int(r9)).map_err(|e| rt::at_node(11, e))?;
                f.end_block(BlockId(5));
                f.charge()?;
                return Ok(None)
            }
            6 => {
                if !ALL { f.charge_n(2)?; }
                // Block 6, from node 13.
                // node 14: Break Transform
                if ALL { f.charge()?; }
                let r11: Vec3 = Transform { translation: Vec3::new(0.125, 1.0, 10.0), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 2.0, -1.0) }.translation;
                if ALL {
                    f.set(Reg(11), Value::Vec3(r11));
                }
                let r12: Quat = Transform { translation: Vec3::new(0.125, 1.0, 10.0), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 2.0, -1.0) }.rotation;
                if ALL {
                    f.set(Reg(12), Value::Quat(r12));
                }
                let r13: Vec3 = Transform { translation: Vec3::new(0.125, 1.0, 10.0), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 2.0, -1.0) }.scale;
                if ALL {
                    f.set(Reg(13), Value::Vec3(r13));
                }
                // node 13: set variable "v3"
                if ALL { f.charge()?; }
                f.store_var(3, Value::Quat(r12)).map_err(|e| rt::at_node(13, e))?;
                // node 13: Copy
                f.charge()?;
                let r10: Quat = r12;
                f.set(Reg(10), Value::Quat(r10));
                f.end_block(BlockId(6));
                f.charge()?;
                return Ok(None)
            }
            7 => {
                // Block 7, from node 15.
                // node 15: set "p.float"
                f.charge()?;
                f.host_set(2, Value::Float(-42.125)).map_err(|e| rt::at_node(15, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(7))])?; }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 8, from node 16.
                // node 17: get "p.entity"
                if ALL { f.charge()?; }
                let r15: Option<Entity> = rt::entity_of(&f.host_value(4, PinType::Entity).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(15), Value::Entity(r15));
                }
                if !ALL { f.charge_n(4)?; }
                // node 9: Break Vec4
                if ALL { f.charge()?; }
                let r4: f64 = f64::from(Vec4::new(2.0, 1.0, -3.25, 0.125).x);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                let r5: f64 = f64::from(Vec4::new(2.0, 1.0, -3.25, 0.125).y);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                let r6: f64 = f64::from(Vec4::new(2.0, 1.0, -3.25, 0.125).z);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: f64 = f64::from(Vec4::new(2.0, 1.0, -3.25, 0.125).w);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                // node 19: Break Quat
                if ALL { f.charge()?; }
                let f10_q = f.quat(Reg(10));
                let r17: f64 = f64::from(f10_q.x);
                if ALL {
                    f.set(Reg(17), Value::Float(r17));
                }
                let r18: f64 = f64::from(f10_q.y);
                if ALL {
                    f.set(Reg(18), Value::Float(r18));
                }
                let r19: f64 = f64::from(f10_q.z);
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                let r20: f64 = f64::from(f10_q.w);
                if ALL {
                    f.set(Reg(20), Value::Float(r20));
                }
                // node 18: Le
                if ALL { f.charge()?; }
                let r16: bool = r7 <= r17;
                if ALL {
                    f.set(Reg(16), Value::Bool(r16));
                }
                // node 16: call "probe::tag", directly
                if ALL { f.charge()?; }
                let a0 = r15;
                let a1 = r16;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(16, rt::arg_failed("probe::tag", "e", e)))?;
                let r14: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(14), Value::Entity(r14));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(8))])?; }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                // Block 9, from node 20.
                // node 20: set variable "v0"
                if ALL { f.charge()?; }
                f.store_var(0, Value::Vec4(Vec4::ZERO)).map_err(|e| rt::at_node(20, e))?;
                if !ALL { f.charge_over(3, &[(1, BlockId(9))])?; }
                // node 20: Copy
                if ALL { f.charge()?; }
                let r21: Vec4 = Vec4::ZERO;
                if ALL {
                    f.set(Reg(21), Value::Vec4(r21));
                }
                f.end_block(BlockId(9));
                if ALL { f.charge()?; }
                // Block 10, from node 21.
                // node 21: set "p.vec3"
                if ALL { f.charge()?; }
                let f2_v = f.get(Reg(2));
                f.host_set(0, f2_v).map_err(|e| rt::at_node(21, e))?;
                f.end_block(BlockId(10));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
