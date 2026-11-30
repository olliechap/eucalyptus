//! Graph `rand_090` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x4e2b56c24f493926`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_090`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_090", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x4e2b56c24f493926;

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
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Int(0),
        ])
        .variable("v0", PinType::Transform, Value::Transform(Transform::IDENTITY))
        .variable("v1", PinType::Int, Value::Int(65536))
        .variable("v2", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(0.5, -1.0, 0.5), rotation: Quat { x: 0.5, y: 0.5, z: 0.5, w: 0.5 }, scale: Vec3::new(-1.0, 2.0, 2.0) }))
        .delay(4)
        .gate(5, false)
        .do_once(11, false)
        .host_items(&["fx.mix", "p.vec2", "p.int"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(4)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(5)), &[])
        .delay_block(4, 0, None)
        .block(5)
        .block(5)
        .block(5)
        .block(5)
        .block(6)
        .block(9)
        .block(11)
        .block(11)
        .block(12)
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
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
                match f.delay(0, 0, None)? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 5.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.gate(1, GateAction::Enter, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 5.
                f.end_block(BlockId(2));
                f.charge()?;
                match f.gate(1, GateAction::Open, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            3 => {
                // Block 3, from node 5.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.gate(1, GateAction::Close, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 5.
                f.end_block(BlockId(4));
                f.charge()?;
                match f.gate(1, GateAction::Toggle, Some(BlockId(4)))? { Some(next) => next, None => return Ok(None) }
            }
            5 => {
                // Block 5, from node 6.
                // node 8: get "p.vec2"
                f.charge()?;
                let r5: Vec2 = rt::vec2_of(&f.host_value(1, PinType::Vec2).map_err(|e| rt::at_node(8, e))?);
                if ALL {
                    f.set(Reg(5), Value::Vec2(r5));
                }
                if !ALL { f.charge_n(2)?; }
                // node 7: Break Vec2
                if ALL { f.charge()?; }
                let r3: f64 = f64::from(r5.x);
                if ALL {
                    f.set(Reg(3), Value::Float(r3));
                }
                let r4: f64 = f64::from(r5.y);
                if ALL {
                    f.set(Reg(4), Value::Float(r4));
                }
                // node 6: call "fx.mix"
                if ALL { f.charge()?; }
                let f1_v = f.get(Reg(1));
                let r2: f64 = rt::float_of(&f.host_call_value(0, &[f1_v, Value::Float(r4)], PinType::Float).map_err(|e| rt::at_node(6, e))?);
                if ALL {
                    f.set(Reg(2), Value::Float(r2));
                }
                if !ALL { f.charge_over(3, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 9.
                // node 10: variable "v1"
                if ALL { f.charge()?; }
                let r6: i64 = f.var_as(1, rt::int_of).map_err(|e| rt::at_node(10, e))?;
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 9: set "p.int"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Int(r6)).map_err(|e| rt::at_node(9, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(6)), (1, BlockId(7))])?; }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                // Block 7, from node 11.
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                match f.do_once(2, false, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 11.
                f.end_block(BlockId(8));
                f.charge()?;
                match f.do_once(2, true, Some(BlockId(9)))? { Some(next) => next, None => return Ok(None) }
            }
            9 => {
                // Block 9, from node 12.
                f.end_block(BlockId(9));
                f.charge()?;
                match f.sequence_first(&[None, None, None]) { Some(next) => next, None => return Ok(None) }
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
