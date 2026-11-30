//! Graph `rand_027` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x8f49b7f592fd09ec`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_027`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_027", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x8f49b7f592fd09ec;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec2(Vec2::new(10.0, 10.0)),
            Value::Float(0.1),
            Value::Int(1),
            Value::Float(0.0),
            Value::Float(-0.0),
        ])
        .variable("v0", PinType::Vec2, Value::Vec2(Vec2::new(-1.0, -1.0)))
        .variable("v1", PinType::Entity, Value::Entity(None))
        .variable("v2", PinType::Vec2, Value::Vec2(Vec2::new(0.5, 2.0)))
        .do_once(5, true)
        .host_items(&["probe::poke", "p.vec2", "probe::bump", "p.vec3", "probe::id", "p.int"])
        .events(&["e2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(4)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(4, EntryEvent::Custom { name: "e2".to_string() }, None, &[])
        .block(5)
        .block(5)
        .block(6)
        .block(7)
        .block(9)
        .block(10)
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
        .capability(HostCapability::EmitEvents)
        .capability(HostCapability::ReadWind)
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    let mut block = block;
    loop {
        block = match block.0 {
            0 => {
                // Block 0, from node 5.
                f.end_block(BlockId(0));
                f.charge()?;
                match f.do_once(0, false, Some(BlockId(2)))? { Some(next) => next, None => return Ok(None) }
            }
            1 => {
                // Block 1, from node 5.
                f.end_block(BlockId(1));
                f.charge()?;
                match f.do_once(0, true, Some(BlockId(2)))? { Some(next) => next, None => return Ok(None) }
            }
            2 => {
                // Block 2, from node 6.
                // node 6: call "probe::poke", directly
                f.charge()?;
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                if !ALL { f.charge_over(3, &[(0, BlockId(2))])?; }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                // Block 3, from node 7.
                // node 8: Vec2Scale
                if ALL { f.charge()?; }
                let r2: Vec2 = Vec2::new(10.0, 10.0) * 0.1;
                if ALL {
                    f.set(Reg(2), Value::Vec2(r2));
                }
                // node 7: set "p.vec2"
                if ALL { f.charge()?; }
                f.host_set(1, Value::Vec2(r2)).map_err(|e| rt::at_node(7, e))?;
                f.end_block(BlockId(3));
                f.charge()?;
                return Ok(None)
            }
            4 => {
                // Block 4, from node 9.
                // node 9: emit "e2"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(9, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 10.
                // node 14: get "p.vec3"
                if ALL { f.charge()?; }
                let r9: Vec3 = rt::vec3_of(&f.host_value(3, PinType::Vec3).map_err(|e| rt::at_node(14, e))?);
                if ALL {
                    f.set(Reg(9), Value::Vec3(r9));
                }
                // node 15: get "p.vec3"
                f.charge()?;
                let r10: Vec3 = rt::vec3_of(&f.host_value(3, PinType::Vec3).map_err(|e| rt::at_node(15, e))?);
                if ALL {
                    f.set(Reg(10), Value::Vec3(r10));
                }
                if !ALL { f.charge_n(7)?; }
                // node 13: Vec3Add
                if ALL { f.charge()?; }
                let r8: Vec3 = r9 + r10;
                if ALL {
                    f.set(Reg(8), Value::Vec3(r8));
                }
                // node 12: wind
                if ALL { f.charge()?; }
                let f0_f = f.float(Reg(0));
                let wind = f.wind(r8, f0_f as f32);
                let r5: Vec3 = wind.0;
                if ALL {
                    f.set(Reg(5), Value::Vec3(r5));
                }
                let r6: f64 = wind.1;
                if ALL {
                    f.set(Reg(6), Value::Float(r6));
                }
                let r7: f64 = wind.2;
                if ALL {
                    f.set(Reg(7), Value::Float(r7));
                }
                // node 11: FloatRound
                if ALL { f.charge()?; }
                let r4: i64 = rt::round_to_int(r6);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                // node 19: time
                if ALL { f.charge()?; }
                let r14: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                let r15: i64 = f.tick();
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                // node 18: IntSub
                if ALL { f.charge()?; }
                let r13: i64 = i64::wrapping_sub(r15, 1);
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 17: IntAdd
                if ALL { f.charge()?; }
                let r12: i64 = i64::wrapping_add(r4, r13);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 22: get "p.int"
                if ALL { f.charge()?; }
                let r18: i64 = rt::int_of(&f.host_value(5, PinType::Int).map_err(|e| rt::at_node(22, e))?);
                if ALL {
                    f.set(Reg(18), Value::Int(r18));
                }
                if !ALL { f.charge_n(5)?; }
                // node 23: time
                if ALL { f.charge()?; }
                let r19: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                let r20: i64 = f.tick();
                if ALL {
                    f.set(Reg(20), Value::Int(r20));
                }
                // node 21: IntMul
                if ALL { f.charge()?; }
                let r17: i64 = i64::wrapping_mul(r18, r20);
                if ALL {
                    f.set(Reg(17), Value::Int(r17));
                }
                // node 20: Int to Float
                if ALL { f.charge()?; }
                let r24: f64 = rt::widen(r17);
                if ALL {
                    f.set(Reg(24), Value::Float(r24));
                }
                // node 20: Le
                if ALL { f.charge()?; }
                let r16: bool = r24 <= -0.0;
                if ALL {
                    f.set(Reg(16), Value::Bool(r16));
                }
                // node 16: call "probe::id", directly
                if ALL { f.charge()?; }
                let a0 = r12;
                let a1 = r16;
                f.direct_call();
                let r11: i64 = crate::probe::api::id(a0, a1);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 10: call "probe::bump", directly
                f.charge()?;
                let a0 = r4;
                let a1 = r11;
                let cx = f.direct_call();
                let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(10, rt::arg_failed("probe::bump", "by", e)))?;
                let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(10, rt::arg_failed("probe::bump", "tag", e)))?;
                let r3: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
                if ALL {
                    f.set(Reg(3), Value::Int(r3));
                }
                f.end_block(BlockId(5));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
