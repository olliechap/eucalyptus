//! Graph `rand_100` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x1032143085edb39e`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_100`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_100", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x1032143085edb39e;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Bool(false),
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(2.25),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.5),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::new(10.0, -3.25, 0.5, 0.125)))
        .variable("v1", PinType::Int, Value::Int(65536))
        .variable("v2", PinType::Vec2, Value::Vec2(Vec2::new(10.0, -1.0)))
        .variable("v3", PinType::Bool, Value::Bool(true))
        .do_once(5, false)
        .delay(19)
        .host_items(&["p.bool", "p.entity", "fx.count", "probe::twice", "p.vec2", "p.int", "p.vec3", "p.float"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(4)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(9)), &[])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(5)
        .block(5)
        .block(6)
        .block(8)
        .block(10)
        .block(13)
        .block(14)
        .block(15)
        .delay_block(19, 1, None)
        .block(24)
        .block(25)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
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
                if !ALL { f.charge_n(2)?; }
                // Block 2, from node 6.
                // node 7: variable "v0"
                if ALL { f.charge()?; }
                let r3: Vec4 = f.var_as(0, rt::vec4_of).map_err(|e| rt::at_node(7, e))?;
                if ALL {
                    f.set(Reg(3), Value::Vec4(r3));
                }
                // node 6: set variable "v0"
                if ALL { f.charge()?; }
                f.store_var(0, Value::Vec4(r3)).map_err(|e| rt::at_node(6, e))?;
                // node 6: Copy
                f.charge()?;
                let r2: Vec4 = r3;
                f.set(Reg(2), Value::Vec4(r2));
                if !ALL { f.charge_over(3, &[(0, BlockId(2))])?; }
                f.end_block(BlockId(2));
                if ALL { f.charge()?; }
                // Block 3, from node 8.
                // node 9: variable "v2"
                if ALL { f.charge()?; }
                let r5: Vec2 = f.var_as(2, rt::vec2_of).map_err(|e| rt::at_node(9, e))?;
                if ALL {
                    f.set(Reg(5), Value::Vec2(r5));
                }
                // node 8: set variable "v2"
                if ALL { f.charge()?; }
                f.store_var(2, Value::Vec2(r5)).map_err(|e| rt::at_node(8, e))?;
                if !ALL { f.charge_end(2, BlockId(3))?; }
                // node 8: Copy
                if ALL { f.charge()?; }
                let r4: Vec2 = r5;
                if ALL {
                    f.set(Reg(4), Value::Vec2(r4));
                }
                f.end_block(BlockId(3));
                if ALL { f.charge()?; }
                return Ok(None)
            }
            4 => {
                // Block 4, from node 10.
                // node 12: get "p.entity"
                f.charge()?;
                let r7: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(7), Value::Entity(r7));
                }
                if !ALL { f.charge_n(2)?; }
                // node 11: EntityEq
                if ALL { f.charge()?; }
                let r6: bool = Value::Entity(r7) == Value::Entity(r7);
                if ALL {
                    f.set(Reg(6), Value::Bool(r6));
                }
                // node 10: set "p.bool"
                if ALL { f.charge()?; }
                f.host_set(0, Value::Bool(r6)).map_err(|e| rt::at_node(10, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
                f.end_block(BlockId(4));
                if ALL { f.charge()?; }
                // Block 5, from node 13.
                // node 13: call "fx.count"
                if ALL { f.charge()?; }
                let r8: i64 = rt::int_of(&f.host_call_value(2, &[], PinType::Int).map_err(|e| rt::at_node(13, e))?);
                if ALL {
                    f.set(Reg(8), Value::Int(r8));
                }
                if !ALL { f.charge_over(2, &[(0, BlockId(5))])?; }
                f.end_block(BlockId(5));
                if ALL { f.charge()?; }
                // Block 6, from node 14.
                // node 14: call "probe::twice"
                if ALL { f.charge()?; }
                let r9: i64 = rt::int_of(&f.host_call_value(3, &[], PinType::Int).map_err(|e| rt::at_node(14, e))?);
                f.set(Reg(9), Value::Int(r9));
                if !ALL { f.charge_over(6, &[(0, BlockId(6))])?; }
                f.end_block(BlockId(6));
                if ALL { f.charge()?; }
                // Block 7, from node 15.
                // node 17: Int to Float
                if ALL { f.charge()?; }
                let f1_f = f.float(Reg(1));
                let r24: f64 = f1_f;
                if ALL {
                    f.set(Reg(24), Value::Float(r24));
                }
                // node 18: Break Vec4
                if ALL { f.charge()?; }
                let f2_v4 = f.vec4(Reg(2));
                let r12: f64 = f64::from(f2_v4.x);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                let r13: f64 = f64::from(f2_v4.y);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: f64 = f64::from(f2_v4.z);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                let r15: f64 = f64::from(f2_v4.w);
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                // node 17: Make Vec2
                if ALL { f.charge()?; }
                let r11: Vec2 = Vec2::new(r24 as f32, r12 as f32);
                if ALL {
                    f.set(Reg(11), Value::Vec2(r11));
                }
                // node 16: Vec2Scale
                if ALL { f.charge()?; }
                let r10: Vec2 = r11 * 2.25;
                if ALL {
                    f.set(Reg(10), Value::Vec2(r10));
                }
                // node 15: set "p.vec2"
                if ALL { f.charge()?; }
                f.host_set(4, Value::Vec2(r10)).map_err(|e| rt::at_node(15, e))?;
                if !ALL { f.charge_over(2, &[(0, BlockId(7))])?; }
                f.end_block(BlockId(7));
                if ALL { f.charge()?; }
                // Block 8, from node 19.
                // node 21: get "p.int"
                if ALL { f.charge()?; }
                let r17: i64 = rt::int_of(&f.host_value(5, PinType::Int).map_err(|e| rt::at_node(21, e))?);
                if ALL {
                    f.set(Reg(17), Value::Int(r17));
                }
                if !ALL { f.charge_end(4, BlockId(8))?; }
                // node 23: IntMin
                if ALL { f.charge()?; }
                let r19: i64 = i64::min(r8, r9);
                if ALL {
                    f.set(Reg(19), Value::Int(r19));
                }
                // node 22: IntMax
                if ALL { f.charge()?; }
                let r18: i64 = i64::max(r19, 0);
                if ALL {
                    f.set(Reg(18), Value::Int(r18));
                }
                // node 20: IntMax
                if ALL { f.charge()?; }
                let r16: i64 = i64::max(r17, r18);
                if ALL {
                    f.set(Reg(16), Value::Int(r16));
                }
                f.end_block(BlockId(8));
                if ALL { f.charge()?; }
                match f.delay(1, r16, None)? { Some(next) => next, None => return Ok(None) }
            }
            9 => {
                // Block 9, from node 24.
                // node 12: get "p.entity"
                f.charge()?;
                let r7: Option<Entity> = rt::entity_of(&f.host_value(1, PinType::Entity).map_err(|e| rt::at_node(12, e))?);
                if ALL {
                    f.set(Reg(7), Value::Entity(r7));
                }
                if !ALL { f.charge_end(2, BlockId(9))?; }
                // node 11: EntityEq
                if ALL { f.charge()?; }
                let r6: bool = Value::Entity(r7) == Value::Entity(r7);
                if ALL {
                    f.set(Reg(6), Value::Bool(r6));
                }
                f.end_block(BlockId(9));
                if ALL { f.charge()?; }
                if r6 { BlockId(10) } else { return Ok(None) }
            }
            10 => {
                if !ALL { f.charge_n(3)?; }
                // Block 10, from node 25.
                // node 26: Int to Float
                if ALL { f.charge()?; }
                let f9_f = f.float(Reg(9));
                let r27: f64 = f9_f;
                if ALL {
                    f.set(Reg(27), Value::Float(r27));
                }
                // node 18: Break Vec4
                if ALL { f.charge()?; }
                let f2_v4 = f.vec4(Reg(2));
                let r12: f64 = f64::from(f2_v4.x);
                if ALL {
                    f.set(Reg(12), Value::Float(r12));
                }
                let r13: f64 = f64::from(f2_v4.y);
                if ALL {
                    f.set(Reg(13), Value::Float(r13));
                }
                let r14: f64 = f64::from(f2_v4.z);
                if ALL {
                    f.set(Reg(14), Value::Float(r14));
                }
                let r15: f64 = f64::from(f2_v4.w);
                if ALL {
                    f.set(Reg(15), Value::Float(r15));
                }
                // node 29: get "p.float"
                if ALL { f.charge()?; }
                let r23: f64 = rt::float_of(&f.host_value(7, PinType::Float).map_err(|e| rt::at_node(29, e))?);
                if ALL {
                    f.set(Reg(23), Value::Float(r23));
                }
                if !ALL { f.charge_n(4)?; }
                // node 28: FloatMul
                if ALL { f.charge()?; }
                let r22: f64 = rt::float_mul(r14, r23);
                if ALL {
                    f.set(Reg(22), Value::Float(r22));
                }
                // node 27: FloatSub
                if ALL { f.charge()?; }
                let r21: f64 = rt::float_sub(0.5, r22);
                if ALL {
                    f.set(Reg(21), Value::Float(r21));
                }
                // node 26: MakeVec3
                if ALL { f.charge()?; }
                let r20: Vec3 = Vec3::new(r27 as f32, r15 as f32, r21 as f32);
                if ALL {
                    f.set(Reg(20), Value::Vec3(r20));
                }
                // node 25: set "p.vec3"
                if ALL { f.charge()?; }
                f.host_set(6, Value::Vec3(r20)).map_err(|e| rt::at_node(25, e))?;
                f.end_block(BlockId(10));
                f.charge()?;
                return Ok(None)
            }
            _ => return Err(rt::missing_block(block)),
        };
    }
}
