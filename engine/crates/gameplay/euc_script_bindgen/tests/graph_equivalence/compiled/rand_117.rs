//! Graph `rand_117` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x0568cd0731dcd481`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_117`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_117", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x0568cd0731dcd481;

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
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Int(0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Int(-5),
            Value::Int(1),
            Value::Float(0.1),
            Value::Entity(None),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.001),
        ])
        .variable("v0", PinType::Vec3, Value::Vec3(Vec3::new(-3.25, 0.125, -1.0)))
        .variable("v1", PinType::Bool, Value::Bool(false))
        .variable("v2", PinType::Int, Value::Int(5))
        .variable("v3", PinType::Vec2, Value::Vec2(Vec2::new(-1.0, 0.125)))
        .host_items(&["p.entity", "probe::pick", "p.int", "probe::bump", "p.vec4", "fx.count", "probe::twice", "probe::tag", "p.quat"])
        .events(&["e1", "e2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, Some(BlockId(8)), &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: Some("t2".to_string()) }, Some(BlockId(12)), &[Reg(3)])
        .entry(5, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(6)
        .block(7)
        .block(10)
        .block(13)
        .block(14)
        .block(21)
        .block(26)
        .block(27)
        .block(28)
        .block(29)
        .block(32)
        .block(33)
        .block(36)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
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
                // node 6: emit "e1"
                f.charge()?;
                f.emit(0).map_err(|e| rt::at_node(6, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
                f.end_block(BlockId(0));
                if ALL { f.charge()?; }
                // Block 1, from node 7.
                // node 9: get "p.entity"
                if ALL { f.charge()?; }
                let r5: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(9, e))?);
                if ALL {
                    f.set(Reg(5), Value::Entity(r5));
                }
                // node 8: call "probe::pick", directly
                f.charge()?;
                let a0 = r5;
                let a1 = None;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(8, rt::arg_failed("probe::pick", "b", e)))?;
                let r4: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(4), Value::Entity(r4));
                }
                // node 7: set "p.entity"
                f.charge()?;
                f.host_set(0, Value::Entity(r4)).map_err(|e| rt::at_node(7, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(1))])?; }
                f.end_block(BlockId(1));
                if ALL { f.charge()?; }
                // Block 2, from node 10.
                // node 12: get "p.int"
                if ALL { f.charge()?; }
                let r7: i64 = rt::int_of(&f.host_value(2, PinType::Int).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                if !ALL { f.charge_n(2)?; }
                // node 11: IntRem
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r6: i64 = rt::int_rem(f1_i, r7);
                if ALL {
                    f.set(Reg(6), Value::Int(r6));
                }
                // node 10: set "p.int"
                if ALL { f.charge()?; }
                f.host_set(2, Value::Int(r6)).map_err(|e| rt::at_node(10, e))?;
                f.end_block(BlockId(2));
                f.charge()?;
                return Ok(None)
            }
            3 => {
                // Block 3, from node 13.
                f.end_block(BlockId(3));
                f.charge()?;
                match f.sequence_first(&[Some(BlockId(4)), None, Some(BlockId(6))]) { Some(next) => next, None => return Ok(None) }
            }
            4 => {
                // Block 4, from node 14.
                // node 12: get "p.int"
                f.charge()?;
                let r7: i64 = rt::int_of(&f.host_value(2, PinType::Int).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(7), Value::Int(r7));
                }
                if !ALL { f.charge_n(7)?; }
                // node 16: IntDiv
                if ALL { f.charge()?; }
                let r10: i64 = rt::int_div(-5, r7);
                if ALL {
                    f.set(Reg(10), Value::Int(r10));
                }
                // node 19: variable "v2"
                if ALL { f.charge()?; }
                let r13: i64 = f.var_as(2, rt::int_of).map_err(|e| rt::at_node(19, e))?;
                if ALL {
                    f.set(Reg(13), Value::Int(r13));
                }
                // node 20: time
                if ALL { f.charge()?; }
                let r14: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                let r15: i64 = f.tick();
                if ALL {
                    f.set(Reg(15), Value::Int(r15));
                }
                // node 18: IntMin
                if ALL { f.charge()?; }
                let r12: i64 = i64::min(r13, r15);
                if ALL {
                    f.set(Reg(12), Value::Int(r12));
                }
                // node 17: IntAdd
                if ALL { f.charge()?; }
                let f1_i = f.int(Reg(1));
                let r11: i64 = i64::wrapping_add(r12, f1_i);
                if ALL {
                    f.set(Reg(11), Value::Int(r11));
                }
                // node 15: IntMin
                if ALL { f.charge()?; }
                let r9: i64 = i64::min(r10, r11);
                if ALL {
                    f.set(Reg(9), Value::Int(r9));
                }
                // node 14: call "probe::bump", directly
                if ALL { f.charge()?; }
                let a0 = r9;
                let a1 = 1;
                let cx = f.direct_call();
                let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(14, rt::arg_failed("probe::bump", "by", e)))?;
                let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(14, rt::arg_failed("probe::bump", "tag", e)))?;
                let r8: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 21.
                // node 25: get "p.vec4"
                if ALL { f.charge()?; }
                let r23: Vec4 = rt::vec4_of(&f.host_value(4, PinType::Vec4).map_err(|e| rt::at_node(25, e))?);
                if ALL {
                    f.set(Reg(23), Value::Vec4(r23));
                }
                if !ALL { f.charge_n(4)?; }
                // node 24: Break Vec4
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
                // node 23: Ne
                if ALL { f.charge()?; }
                let r18: bool = r21 != 0.1;
                if ALL {
                    f.set(Reg(18), Value::Bool(r18));
                }
                // node 22: BoolNot
                if ALL { f.charge()?; }
                let r17: bool = !r18;
                if ALL {
                    f.set(Reg(17), Value::Bool(r17));
                }
                // node 21: set variable "v1"
                if ALL { f.charge()?; }
                f.store_var(1, Value::Bool(r17)).map_err(|e| rt::at_node(21, e))?;
                if !ALL { f.charge_end(2, BlockId(5))?; }
                // node 21: Copy
                if ALL { f.charge()?; }
                let r16: bool = r17;
                if ALL {
                    f.set(Reg(16), Value::Bool(r16));
                }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            6 => {
                // Block 6, from node 26.
                // node 26: emit "e2"
                f.charge()?;
                f.emit(1).map_err(|e| rt::at_node(26, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(6))])?; }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                // Block 7, from node 27.
                // node 27: call "fx.count"
                if ALL { f.charge()?; }
                let r24: i64 = rt::int_of(&f.host_call_value(5, &[], PinType::Int).map_err(|e| rt::at_node(27, e))?);
                if ALL {
                    f.set(Reg(24), Value::Int(r24));
                }
                f.end_block(BlockId(7));
                f.charge()?;
                return Ok(None)
            }
            8 => {
                // Block 8, from node 28.
                // node 28: call "probe::twice"
                f.charge()?;
                let r25: i64 = rt::int_of(&f.host_call_value(6, &[], PinType::Int).map_err(|e| rt::at_node(28, e))?);
                if ALL {
                    f.set(Reg(25), Value::Int(r25));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(8))])?; }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                // Block 9, from node 29.
                // node 31: get "p.entity"
                if ALL { f.charge()?; }
                let r27: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(31, e))?);
                if ALL {
                    f.set(Reg(27), Value::Entity(r27));
                }
                // node 30: call "probe::pick", directly
                f.charge()?;
                let a0 = None;
                let a1 = r27;
                f.direct_call();
                let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(30, rt::arg_failed("probe::pick", "b", e)))?;
                let r26: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
                if ALL {
                    f.set(Reg(26), Value::Entity(r26));
                }
                // node 29: set "p.entity"
                f.charge()?;
                f.host_set(0, Value::Entity(r26)).map_err(|e| rt::at_node(29, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(9))])?; }
                f.end_block(BlockId(9));
                if ALL { f.charge()?; }
                // Block 10, from node 32.
                // node 32: call "fx.count"
                if ALL { f.charge()?; }
                let r28: i64 = rt::int_of(&f.host_call_value(5, &[], PinType::Int).map_err(|e| rt::at_node(32, e))?);
                if ALL {
                    f.set(Reg(28), Value::Int(r28));
                }
                if !ALL { f.charge_over(4, &[(0, BlockId(10))])?; }
                f.end_block(BlockId(10));
                if ALL { f.charge()?; }
                // Block 11, from node 33.
                // node 35: Break Quat
                if ALL { f.charge()?; }
                let r31: f64 = f64::from(Quat::IDENTITY.x);
                if ALL {
                    f.set(Reg(31), Value::Float(r31));
                }
                let r32: f64 = f64::from(Quat::IDENTITY.y);
                if ALL {
                    f.set(Reg(32), Value::Float(r32));
                }
                let r33: f64 = f64::from(Quat::IDENTITY.z);
                if ALL {
                    f.set(Reg(33), Value::Float(r33));
                }
                let r34: f64 = f64::from(Quat::IDENTITY.w);
                if ALL {
                    f.set(Reg(34), Value::Float(r34));
                }
                // node 34: Ne
                if ALL { f.charge()?; }
                let r30: bool = r32 != 0.001;
                if ALL {
                    f.set(Reg(30), Value::Bool(r30));
                }
                // node 33: set variable "v1"
                if ALL { f.charge()?; }
                f.store_var(1, Value::Bool(r30)).map_err(|e| rt::at_node(33, e))?;
                if !ALL { f.charge_end(2, BlockId(11))?; }
                // node 33: Copy
                if ALL { f.charge()?; }
                let r29: bool = r30;
                if ALL {
                    f.set(Reg(29), Value::Bool(r29));
                }
                f.end_block(BlockId(11));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            12 => {
                // Block 12, from node 36.
                // node 37: get "p.entity"
                f.charge()?;
                let r36: Option<Entity> = rt::entity_of(&f.host_value(0, PinType::Entity).map_err(|e| rt::at_node(37, e))?);
                if ALL {
                    f.set(Reg(36), Value::Entity(r36));
                }
                // node 25: get "p.vec4"
                f.charge()?;
                let r23: Vec4 = rt::vec4_of(&f.host_value(4, PinType::Vec4).map_err(|e| rt::at_node(25, e))?);
                if ALL {
                    f.set(Reg(23), Value::Vec4(r23));
                }
                if !ALL { f.charge_n(2)?; }
                // node 24: Break Vec4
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
                // node 41: get "p.quat"
                if ALL { f.charge()?; }
                let r43: Quat = rt::quat_of(&f.host_value(8, PinType::Quat).map_err(|e| rt::at_node(41, e))?);
                if ALL {
                    f.set(Reg(43), Value::Quat(r43));
                }
                if !ALL { f.charge_n(5)?; }
                // node 40: Break Quat
                if ALL { f.charge()?; }
                let r39: f64 = f64::from(r43.x);
                if ALL {
                    f.set(Reg(39), Value::Float(r39));
                }
                let r40: f64 = f64::from(r43.y);
                if ALL {
                    f.set(Reg(40), Value::Float(r40));
                }
                let r41: f64 = f64::from(r43.z);
                if ALL {
                    f.set(Reg(41), Value::Float(r41));
                }
                let r42: f64 = f64::from(r43.w);
                if ALL {
                    f.set(Reg(42), Value::Float(r42));
                }
                // node 39: FloatMul
                if ALL { f.charge()?; }
                let r38: f64 = rt::float_mul(r21, r42);
                if ALL {
                    f.set(Reg(38), Value::Float(r38));
                }
                // node 42: time
                if ALL { f.charge()?; }
                let r44: f64 = f.game_seconds();
                if ALL {
                    f.set(Reg(44), Value::Float(r44));
                }
                let r45: i64 = f.tick();
                if ALL {
                    f.set(Reg(45), Value::Int(r45));
                }
                // node 38: Ge
                if ALL { f.charge()?; }
                let r37: bool = r38 >= r44;
                if ALL {
                    f.set(Reg(37), Value::Bool(r37));
                }
                // node 36: call "probe::tag", directly
                if ALL { f.charge()?; }
                let a0 = r36;
                let a1 = r37;
                let cx = f.direct_call();
                let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(36, rt::arg_failed("probe::tag", "e", e)))?;
                let r35: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
                if ALL {
                    f.set(Reg(35), Value::Entity(r35));
                }
                f.end_block(BlockId(12));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
