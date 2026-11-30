//! Graph `rand_174` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x0083d2e68380d612`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_174`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_174", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x0083d2e68380d612;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Entity(None),
            Value::Int(0),
            Value::Entity(None),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Bool(false),
            Value::Entity(None),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Vec3(Vec3::new(0.125, 0.125, 0.5)),
            Value::Float(0.001),
            Value::Float(100.0),
            Value::Float(1234.5678),
            Value::Float(0.0),
            Value::Int(0),
        ])
        .variable("v0", PinType::Entity, Value::Entity(None))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::new(-1.0, -3.25, 1.0)))
        .variable("v2", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .do_once(18, true)
        .host_items(&["p.entity", "fx.count", "fx.note", "probe::pick", "probe::poke", "p.bool", "p.float", "probe::tag", "fx.mix", "probe::ratio", "p.int"])
        .events(&["e1"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(4)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .block(4)
        .block(5)
        .block(8)
        .block(9)
        .block(11)
        .block(12)
        .block(18)
        .block(18)
        .block(19)
        .block(20)
        .block(30)
        .block(31)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
        .capability(HostCapability::CallFunction("probe::ratio".to_string()))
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
                // node 4: emit "e1"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(4, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 5.
                // node 7: get "p.entity"
                if ALL { f.charge()?; }
                let r3: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(7, e))?);
                if ALL {
                    f.set(Reg(3), Value::Entity(r3));
                }
                if !ALL { f.charge_end(2, BlockId(1))?; }
                // node 6: EntityEq
                if ALL { f.charge()?; }
                let r2: bool = Value::Entity(r3) == Value::Entity(None);
                if ALL {
                    f.set(Reg(2), Value::Bool(r2));
                }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                if r2 { BlockId(2) } else { BlockId(3) }
            }
            2 => {
                // Block 2, from node 8.
                // node 8: call "fx.count"
                f.charge()?;
                let r4: i64 = rt::int_of(&f.host_call_value(1, &[], PinType::Int).map_err(|e| rt::at_node(8, e))?);
                if ALL {
                    f.set(Reg(4), Value::Int(r4));
                }
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 9.
                // node 7: get "p.entity"
                f.charge()?;
                let r3: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(7, e))?);
                if ALL {
                    f.set(Reg(3), Value::Entity(r3));
                }
                // node 10: call "probe::pick", directly
                f.charge()?;
                let a0 = None;
                let a1 = r3;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(10, rt::arg_failed("probe::pick", "b", e)))?;
                let r5: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(5), Value::Entity(r5));
                }
                // node 9: call "fx.note"
                f.charge()?;
                f.host_call(2, &[Value::Entity(r5), Value::Vec3(Vec3::new(0.125, 0.125, 0.5))], None).map_err(|e| rt::at_node(9, e))?;
                f.end_block(BlockId(3));
                f.charge()?;
                return Ok(None)
            }
            4 => {
                // Block 4, from node 11.
                // node 11: call "probe::poke", directly
                f.charge()?;
                let cx = f.direct_call();
                crate::probe::api::poke(rt::lend_mut(cx));
                if !ALL { f.charge_over(3, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 12.
                // node 16: time
                if ALL { f.charge()?; }
                let r9: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                let r10: i64 = f.tick();
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 17: get "p.float"
                if ALL { f.charge()?; }
                let r11: f64 = rt::float_of(&f.host_value(6, PinType::Float).map_err(|e| rt::at_node(17, e))?);
                if ALL {
                    f.set(Reg(11), Value::Float(r11));
                }
                if !ALL { f.charge_n(4)?; }
                // node 15: FloatMin
                if ALL { f.charge()?; }
                let r8: f64 = rt::float_min(r9, r11);
                if ALL {
                    f.set(Reg(8), Value::Float(r8));
                }
                // node 14: Gt
                if ALL { f.charge()?; }
                let r7: bool = 0.001 > r8;
                if ALL {
                    f.set(Reg(7), Value::Bool(r7));
                }
                // node 13: BoolNot
                if ALL { f.charge()?; }
                let r6: bool = !r7;
                if ALL {
                    f.set(Reg(6), Value::Bool(r6));
                }
                // node 12: set "p.bool"
                if ALL { f.charge()?; }
                f.host_set(5, Value::Bool(r6)).map_err(|e| rt::at_node(12, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(5)), (1, BlockId(6))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 18.
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                match f.do_once(0, false, Some(BlockId(8)))? { Some(next) => next, None => return Ok(None) }
            }
            7 => {
                // Block 7, from node 18.
                f.end_block(BlockId(7));
                f.charge()?;
                match f.do_once(0, true, Some(BlockId(8)))? { Some(next) => next, None => return Ok(None) }
            }
            8 => {
                // Block 8, from node 19.
                f.end_block(BlockId(8));
                f.charge()?;
                match f.sequence_first(&[Some(BlockId(9)), Some(BlockId(10)), Some(BlockId(11))]) { Some(next) => next, None => return Ok(None) }
            }
            9 => {
                // Block 9, from node 20.
                // node 21: get "p.entity"
                f.charge()?;
                let r13: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(21, e))?);
                if ALL {
                    f.set(Reg(13), Value::Entity(r13));
                }
                if !ALL { f.charge_n(9)?; }
                // node 24: variable "v0"
                if ALL { f.charge()?; }
                let r16: Option<Entity> = f.var_as(0, rt::entity_of).map_err(|e| rt::at_node(24, e))?;
                if ALL {
                    f.set(Reg(16), Value::Entity(r16));
                }
                // node 23: EntityValid
                if ALL { f.charge()?; }
                let r15: bool = matches!(Value::Entity(r16), Value::Entity(Some(_)));
                if ALL {
                    f.set(Reg(15), Value::Bool(r15));
                }
                // node 27: time
                if ALL { f.charge()?; }
                let r19: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(19), Value::Float(r19));
                }
                let r20: i64 = f.tick();
                if ALL {
                    f.set(Reg(20), Value::Int(r20));
                }
                // node 26: Ne
                if ALL { f.charge()?; }
                let r18: bool = r19 != 100.0;
                if ALL {
                    f.set(Reg(18), Value::Bool(r18));
                }
                // node 29: time
                if ALL { f.charge()?; }
                let r22: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                let r23: i64 = f.tick();
                if ALL {
                    f.set(Reg(23), Value::Int(r23));
                }
                // node 28: Le
                if ALL { f.charge()?; }
                let r21: bool = r22 <= 1234.5678;
                if ALL {
                    f.set(Reg(21), Value::Bool(r21));
                }
                // node 25: BoolOr
                if ALL { f.charge()?; }
                let r17: bool = r18 || r21;
                if ALL {
                    f.set(Reg(17), Value::Bool(r17));
                }
                // node 22: BoolOr
                if ALL { f.charge()?; }
                let r14: bool = r15 || r17;
                if ALL {
                    f.set(Reg(14), Value::Bool(r14));
                }
                // node 20: call "probe::tag", directly
                if ALL { f.charge()?; }
                let a0 = r13;
                let a1 = r14;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(20, rt::arg_failed("probe::tag", "e", e)))?;
                let r12: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(12), Value::Entity(r12));
                }
                f.end_block(BlockId(9));
                f.charge()?;
                return Ok(None)
            }
            10 => {
                if !ALL { f.charge_n(3)?; }
                // Block 10, from node 30.
                // node 16: time
                if ALL { f.charge()?; }
                let r9: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(9), Value::Float(r9));
                }
                let r10: i64 = f.tick();
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 30: Int to Float
                if ALL { f.charge()?; }
                let r38: f64 = rt::widen(r10);
                if ALL {
                    f.set(Reg(38), Value::Float(r38));
                }
                // node 30: set "p.float"
                if ALL { f.charge()?; }
                f.host_set(6, Value::Float(r38)).map_err(|e| rt::at_node(30, e))?;
                f.end_block(BlockId(10));
                f.charge()?;
                return Ok(None)
            }
            11 => {
                if !ALL { f.charge_n(4)?; }
                // Block 11, from node 31.
                // node 34: time
                if ALL { f.charge()?; }
                let r27: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(27), Value::Float(r27));
                }
                let r28: i64 = f.tick();
                if ALL {
                    f.set(Reg(28), Value::Int(r28));
                }
                // node 35: time
                if ALL { f.charge()?; }
                let r29: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(29), Value::Float(r29));
                }
                let r30: i64 = f.tick();
                if ALL {
                    f.set(Reg(30), Value::Int(r30));
                }
                // node 33: IntRem
                if ALL { f.charge()?; }
                let r26: i64 = rt::int_rem(r28, r30);
                if ALL {
                    f.set(Reg(26), Value::Int(r26));
                }
                // node 36: get "p.int"
                if ALL { f.charge()?; }
                let r31: i64 = rt::int_of(&f.host_value(10, PinType::Int).map_err(|e| rt::at_node(36, e))?);
                if ALL {
                    f.set(Reg(31), Value::Int(r31));
                }
                // node 32: call "probe::ratio", directly
                f.charge()?;
                let a0 = r26;
                let a1 = r31;
                f.direct_call();
                let r25: f64 = crate::probe::api::ratio(a0, a1).map_err(|e| rt::at_node(32, rt::failed("probe::ratio", e)))?;
                if ALL {
                    f.set(Reg(25), Value::Float(r25));
                }
                // node 31: call "fx.mix"
                f.charge()?;
                let r24: f64 = rt::float_of(&f.host_call_value(8, &[Value::Int(0), Value::Float(r25)], PinType::Float).map_err(|e| rt::at_node(31, e))?);
                if ALL {
                    f.set(Reg(24), Value::Float(r24));
                }
                f.end_block(BlockId(11));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
