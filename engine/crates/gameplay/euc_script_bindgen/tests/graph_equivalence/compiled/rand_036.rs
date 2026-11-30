//! Graph `rand_036` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x280a344da9ec20ef`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_036`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_036", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x280a344da9ec20ef;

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
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
        ])
        .variable("v0", PinType::Bool, Value::Bool(false))
        .variable("v1", PinType::Entity, Value::Entity(None))
        .host_items(&["p.vec3", "p.transform", "p.float", "probe::tag", "p.bool"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, None, &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: None }, None, &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: None }, None, &[Reg(3)])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(6)
        .block(17)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
        .capability(HostCapability::ReadWind)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 6.
            // node 10: get "p.transform"
            f.charge()?;
            let r9: Transform = rt::transform_of(&f.host_value(1, PinType::Transform).map_err(|e| rt::at_node(10, e))?);
            if ALL {
                f.set(Reg(9), Value::Transform(r9));
            }
            // node 11: get "p.transform"
            f.charge()?;
            let r10: Transform = rt::transform_of(&f.host_value(1, PinType::Transform).map_err(|e| rt::at_node(11, e))?);
            if ALL {
                f.set(Reg(10), Value::Transform(r10));
            }
            if !ALL { f.charge_n(4)?; }
            // node 9: TransformMul
            if ALL { f.charge()?; }
            let r8: Transform = r9.mul_transform(&r10);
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
            // node 14: time
            if ALL { f.charge()?; }
            let r15: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(15), Value::Float(r15));
            }
            let r16: i64 = f.tick();
            if ALL {
                f.set(Reg(16), Value::Int(r16));
            }
            // node 15: get "p.float"
            if ALL { f.charge()?; }
            let r17: f64 = rt::float_of(&f.host_value(2, PinType::Float).map_err(|e| rt::at_node(15, e))?);
            if ALL {
                f.set(Reg(17), Value::Float(r17));
            }
            if !ALL { f.charge_n(5)?; }
            // node 16: time
            if ALL { f.charge()?; }
            let r18: f64 = f.game_seconds();
            if ALL {
                f.set(Reg(18), Value::Float(r18));
            }
            let r19: i64 = f.tick();
            if ALL {
                f.set(Reg(19), Value::Int(r19));
            }
            // node 13: FloatClamp
            if ALL { f.charge()?; }
            let r14: f64 = rt::float_clamp(r15, r17, r18);
            if ALL {
                f.set(Reg(14), Value::Float(r14));
            }
            // node 12: wind
            if ALL { f.charge()?; }
            let wind = f.wind(r5, r14 as f32);
            let r11: Vec3 = wind.0;
            if ALL {
                f.set(Reg(11), Value::Vec3(r11));
            }
            let r12: f64 = wind.1;
            if ALL {
                f.set(Reg(12), Value::Float(r12));
            }
            let r13: f64 = wind.2;
            if ALL {
                f.set(Reg(13), Value::Float(r13));
            }
            // node 7: Vec3Add
            if ALL { f.charge()?; }
            let r4: Vec3 = r5 + r11;
            if ALL {
                f.set(Reg(4), Value::Vec3(r4));
            }
            // node 6: set "p.vec3"
            if ALL { f.charge()?; }
            f.host_set(0, Value::Vec3(r4)).map_err(|e| rt::at_node(6, e))?;
            if !ALL { f.charge_over(3, &[(0, BlockId(0))])?; }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 17.
            // node 18: variable "v1"
            if ALL { f.charge()?; }
            let r21: Option<Entity> = f.var_as(1, rt::entity_of).map_err(|e| rt::at_node(18, e))?;
            if ALL {
                f.set(Reg(21), Value::Entity(r21));
            }
            // node 19: get "p.bool"
            if ALL { f.charge()?; }
            let r22: bool = rt::bool_of(&f.host_value(4, PinType::Bool).map_err(|e| rt::at_node(19, e))?);
            if ALL {
                f.set(Reg(22), Value::Bool(r22));
            }
            // node 17: call "probe::tag", directly
            f.charge()?;
            let a0 = r21;
            let a1 = r22;
            let cx = f.direct_call();
            let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(17, rt::arg_failed("probe::tag", "e", e)))?;
            let r20: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
            if ALL {
                f.set(Reg(20), Value::Entity(r20));
            }
            f.end_block(BlockId(1));
            f.charge()?;
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
