//! Graph `rand_130` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x70a4f78d3980e8fe`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_130`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_130", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x70a4f78d3980e8fe;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Quat(Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 }),
            Value::Vec3(Vec3::new(1.0, 0.0, 10.0)),
            Value::Int(0),
        ])
        .variable("v0", PinType::Transform, Value::Transform(Transform::IDENTITY))
        .host_items(&["fx.note", "fx.fail", "p.int", "p.entity", "probe::pick"])
        .events(&["e2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(5)
        .block(10)
        .block(11)
        .block(12)
        .block(15)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                if !ALL { f.charge_n(5)?; }
                // Block 0, from node 5.
                // node 9: variable "v0"
                if ALL { f.charge()?; }
                let r8: Transform = f.var_as(0, rt::transform_of).map_err(|e| rt::at_node(9, e))?;
                if ALL {
                    f.set(Reg(8), Value::Transform(r8));
                }
                // node 8: Break Transform
                if ALL { f.charge()?; }
                let r5: Vec3 = r8.translation;
                if ALL {
                    f.set(Reg(5), Value::Vec3(r5));
                }
                let r6: Quat = r8.rotation;
                if ALL {
                    f.set(Reg(6), Value::Quat(r6));
                }
                let r7: Vec3 = r8.scale;
                if ALL {
                    f.set(Reg(7), Value::Vec3(r7));
                }
                // node 7: QuatMul
                if ALL { f.charge()?; }
                let r4: Quat = Quat { x: -0.18257418, y: 0.36514837, z: -0.5477226, w: 0.7302967 } * r6;
                if ALL {
                    f.set(Reg(4), Value::Quat(r4));
                }
                // node 6: QuatRotate
                if ALL { f.charge()?; }
                let r3: Vec3 = r4.rotate(Vec3::new(1.0, 0.0, 10.0));
                if ALL {
                    f.set(Reg(3), Value::Vec3(r3));
                }
                // node 5: call "fx.note"
                if ALL { f.charge()?; }
                let f2_v = f.get(Reg(2));
                f.host_call(0, &[f2_v, Value::Vec3(r3)], None).map_err(|e| rt::at_node(5, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 10.
                // node 10: emit "e2"
                if ALL { f.charge()?; }
                f.emit(0).map_err(|e| rt::at_node(10, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1)), (1, BlockId(2))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 11.
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                match f.sequence_first(&[None, None, None]) { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 12.
                // node 14: get "p.int"
                f.charge()?;
                let r11: i64 = rt::int_of(&f.host_value(2, PinType::Int).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                if !ALL { f.charge_n(2)?; }
                // node 13: IntMul
                if ALL { f.charge()?; }
                let r10: i64 = i64::wrapping_mul(0, r11);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 12: call "fx.fail"
                if ALL { f.charge()?; }
                let r9: i64 = rt::int_of(&f.host_call_value(1, &[Value::Int(r10)], PinType::Int).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(3))])?; }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                // Block 4, from node 15.
                // node 17: get "p.entity"
                if ALL { f.charge()?; }
                let r13: Option<Entity> = rt::entity_of(&f.host_value(3, PinType::Entity).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(13), Value::Entity(r13));
                }
                // node 16: call "probe::pick", directly
                f.charge()?;
                let a0 = r13;
                let a1 = r13;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(16, rt::arg_failed("probe::pick", "b", e)))?;
                let r12: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(12), Value::Entity(r12));
                }
                // node 15: set "p.entity"
                f.charge()?;
                f.host_set(3, Value::Entity(r12)).map_err(|e| rt::at_node(15, e))?;
                f.end_block(BlockId(4));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
