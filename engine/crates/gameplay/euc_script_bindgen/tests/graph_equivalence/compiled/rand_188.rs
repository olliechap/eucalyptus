//! Graph `rand_188` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xcea8af06ea2cf1e4`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_188`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_188", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xcea8af06ea2cf1e4;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec2(Vec2::ZERO),
            Value::Entity(None),
            Value::Entity(None),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::new(-1.0, 0.125, -3.25)),
            Value::Vec2(Vec2::ZERO),
            Value::Vec3(Vec3::new(-1.0, -1.0, 0.125)),
            Value::Float(-42.125),
            Value::Vec3(Vec3::new(-1.0, 0.125, -3.25)),
        ])
        .variable("v0", PinType::Vec2, Value::Vec2(Vec2::new(0.125, 1.0)))
        .variable("v1", PinType::Quat, Value::Quat(Quat::IDENTITY))
        .do_once(9, false)
        .gate(20, true)
        .host_items(&["fx.wrong", "probe::poke", "p.entity", "probe::pick", "p.vec3"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(2)), &[])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(8)), &[])
        .block(5)
        .block(8)
        .block(9)
        .block(9)
        .block(10)
        .block(11)
        .block(12)
        .block(13)
        .block(16)
        .block(17)
        .block(19)
        .block(20)
        .block(20)
        .block(20)
        .block(20)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                if !ALL { f.charge_n(3)?; }
                // Block 0, from node 5.
                // node 7: QuatFromEuler
                if ALL { f.charge()?; }
                let r7: Quat = rt::quat_from_euler(Vec3::new(-1.0, 0.125, -3.25));
                if ALL {
                    f.set(Reg(7), Value::Quat(r7));
                }
                // node 6: Break Quat
                if ALL { f.charge()?; }
                let r3: f64 = f64::from(r7.x);
                if ALL {
                    f.set(Reg(3), Value::Float(r3));
                }
                let r4: f64 = f64::from(r7.y);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                let r5: f64 = f64::from(r7.z);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                let r6: f64 = f64::from(r7.w);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                // node 5: call "fx.wrong"
                if ALL { f.charge()?; }
                let r2: f64 = rt::float_of(&f.host_call_value(0, &[Value::Float(r4)], PinType::Float).map_err(|e| rt::at_node(5, e))?);
                if ALL {
                    f.set(Reg(2), Value::Float(r2));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 8.
                // node 8: call "probe::poke", directly
                if ALL { f.charge()?; }
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                f.end_block(BlockId(1));
                f.charge()?;
                return Ok(None)
            }
            2 => {
                // Block 2, from node 9.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.do_once(0, false, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 9.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.do_once(0, true, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 10.
                // node 10: set variable "v0"
                f.charge()?;
                f.store_var(0, Value::Vec2(Vec2::ZERO)).map_err(|e| rt::at_node(10, e))?;
                if !ALL { f.charge_over(3, &[(1, BlockId(4)), (2, BlockId(5))])?; }
                // node 10: Copy
                if ALL { f.charge()?; }
                let r8: Vec2 = Vec2::ZERO;
                if ALL {
                    f.set(Reg(8), Value::Vec2(r8));
                }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 11.
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                match f.sequence_first(&[Some(BlockId(6)), Some(BlockId(7))]) { Some(next) => next, None => return Ok(None) }
            }
            6 => {
                // Block 6, from node 12.
                // node 12: call "probe::poke", directly
                f.charge()?;
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                f.end_block(BlockId(6));
                f.charge()?;
                return Ok(None)
            }
            7 => {
                // Block 7, from node 13.
                // node 15: get "p.entity"
                f.charge()?;
                let r10: Option<Entity> = rt::entity_of(&f.host_value(2, PinType::Entity).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(10), Value::Entity(r10));
                }
                // node 14: call "probe::pick", directly
                f.charge()?;
                let a0 = r10;
                let a1 = r10;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(14, rt::arg_failed("probe::pick", "b", e)))?;
                let r9: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(9), Value::Entity(r9));
                }
                // node 13: set "p.entity"
                f.charge()?;
                f.host_set(2, Value::Entity(r9)).map_err(|e| rt::at_node(13, e))?;
                f.end_block(BlockId(7));
                f.charge()?;
                return Ok(None)
            }
            8 => {
                // Block 8, from node 16.
                // node 16: set "p.vec3"
                f.charge()?;
                f.host_set(4, Value::Vec3(Vec3::new(-1.0, -1.0, 0.125))).map_err(|e| rt::at_node(16, e))?;
                if !ALL { f.charge_over(5, &[(0, BlockId(8))])?; }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                // Block 9, from node 17.
                // node 7: QuatFromEuler
                if ALL { f.charge()?; }
                let r7: Quat = rt::quat_from_euler(Vec3::new(-1.0, 0.125, -3.25));
                if ALL {
                    f.set(Reg(7), Value::Quat(r7));
                }
                // node 6: Break Quat
                if ALL { f.charge()?; }
                let r3: f64 = f64::from(r7.x);
                if ALL {
                    f.set(Reg(3), Value::Float(r3));
                }
                let r4: f64 = f64::from(r7.y);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                let r5: f64 = f64::from(r7.z);
                if ALL {
                    f.set(Reg(5), Value::Float(r5));
                }
                let r6: f64 = f64::from(r7.w);
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                // node 18: MakeVec3
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let r11: Vec3 = Vec3::new(-42.125, r6 as f32, f0_f as f32);
                if ALL {
                    f.set(Reg(11), Value::Vec3(r11));
                }
                // node 17: set "p.vec3"
                if ALL { f.charge()?; }
                f.host_set(4, Value::Vec3(r11)).map_err(|e| rt::at_node(17, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(9)), (1, BlockId(10))])?; }
                f.end_block(BlockId(9));
                if ALL { f.charge()?; }
                // Block 10, from node 19.
                f.end_block(BlockId(10));
                if ALL { f.charge()?; }
                match f.sequence_first(&[None, Some(BlockId(12))]) { Some(next) => next, None => return Ok(None) }
            }
            11 => {
                // Block 11, from node 20.
                f.end_block(BlockId(11));
                f.charge()?;
                match f.gate(1, GateAction::Enter, None)? { Some(next) => next, None => return Ok(None) }
            }
            12 => {
                // Block 12, from node 20.
                f.end_block(BlockId(12));
                f.charge()?;
                match f.gate(1, GateAction::Open, None)? { Some(next) => next, None => return Ok(None) }
            }
            13 => {
                // Block 13, from node 20.
                f.end_block(BlockId(13));
                f.charge()?;
                match f.gate(1, GateAction::Close, None)? { Some(next) => next, None => return Ok(None) }
            }
            14 => {
                // Block 14, from node 20.
                f.end_block(BlockId(14));
                f.charge()?;
                match f.gate(1, GateAction::Toggle, None)? { Some(next) => next, None => return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
