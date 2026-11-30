//! Graph `rand_024` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x73e60f826d4be144`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_024`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_024", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x73e60f826d4be144;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(-0.0),
        ])
        .variable("v0", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(1.0, 1.0, 1.0), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(2.0, 1.0, 0.5) }))
        .variable("v1", PinType::Bool, Value::Bool(true))
        .variable("v2", PinType::Float, Value::Float(1.0))
        .delay(4)
        .host_items(&["probe::id", "p.int", "p.float", "p.transform", "fx.wrong"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::TriggerEnter { trigger: None }, None, &[Reg(0)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .delay_block(4, 0, Some(BlockId(1)))
        .block(13)
        .block(15)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                if !ALL { f.charge_n(2)?; }
                // Block 0, from node 4.
                // node 7: time
                if ALL { f.charge()?; }
                let r3: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(3), Value::Float(r3));
                }
                let r4: i64 = f.tick();
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                // node 8: get "p.int"
                if ALL { f.charge()?; }
                let r5: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(8, e))?);
                if ALL {
                    f.set(Reg(5), Value::Int(r5));
                }
                if !ALL { f.charge_n(2)?; }
                // node 6: IntSub
                if ALL { f.charge()?; }
                let r2: i64 = i64::wrapping_sub(r4, r5);
                if ALL {
                    f.set(Reg(2), Value::Int(r2));
                }
                // node 10: get "p.float"
                if ALL { f.charge()?; }
                let r7: f64 = rt::float_of(&f.host_value(2, PinType::Float).map_err(|e| rt::at_node(10, e))?);
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                if !ALL { f.charge_n(4)?; }
                // node 12: variable "v2"
                if ALL { f.charge()?; }
                let r9: f64 = f.var_as(2, rt::float_of).map_err(|e| rt::at_node(12, e))?;
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                // node 11: FloatLerp
                if ALL { f.charge()?; }
                let r8: f64 = rt::float_lerp(r9, -0.0, r9);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                // node 9: Ne
                if ALL { f.charge()?; }
                let r6: bool = r7 != r8;
                if ALL {
                    f.set(Reg(6), Value::Bool(r6));
                }
                // node 5: call "probe::id", directly
                if ALL { f.charge()?; }
                let a0 = r2;
                let a1 = r6;
                f.direct_call();
                let r1: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(1), Value::Int(r1));
                }
                f.end_block(BlockId(0));
                f.charge()?;
                match f.delay(0, r1, Some(BlockId(1)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 13.
                // node 14: get "p.transform"
                f.charge()?;
                let r11: Transform = rt::transform_of(&f.host_value(3, PinType::Transform).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(11), Value::Transform(r11));
                }
                // node 13: set variable "v0"
                f.charge()?;
                f.store_var(0, Value::Transform(r11)).map_err(|e| rt::at_node(13, e))?;
                if !ALL { f.charge_over(3, &[(1, BlockId(1))])?; }
                // node 13: Copy
                if ALL { f.charge()?; }
                let r10: Transform = r11;
                if ALL {
                    f.set(Reg(10), Value::Transform(r10));
                }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 15.
                // node 16: get "p.float"
                if ALL { f.charge()?; }
                let r13: f64 = rt::float_of(&f.host_value(2, PinType::Float).map_err(|e| rt::at_node(16, e))?);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                // node 15: call "fx.wrong"
                f.charge()?;
                let r12: f64 = rt::float_of(&f.host_call_value(4, &[Value::Float(r13)], PinType::Float).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
