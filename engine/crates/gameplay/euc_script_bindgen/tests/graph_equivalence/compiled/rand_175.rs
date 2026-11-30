//! Graph `rand_175` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x3a1d0c83e803363d`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_175`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_175", FINGERPRINT, 4, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x3a1d0c83e803363d;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
        ])
        .variable("v0", PinType::Float, Value::Float(-0.0))
        .variable("v1", PinType::Float, Value::Float(-1.0))
        .variable("v2", PinType::Float, Value::Float(0.0))
        .variable("v3", PinType::Vec2, Value::Vec2(Vec2::new(0.0, -1.0)))
        .host_items(&["p.quat", "p.vec2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(1)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::TriggerExit { trigger: Some("t2".to_string()) }, None, &[Reg(3)])
        .entry(5, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .entry(6, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(7)
        .block(13)
        .block(20)
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
}

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            // Block 0, from node 7.
            // node 11: get "p.quat"
            f.charge()?;
            let r11: Quat = rt::quat_of(&f.host_value(0, PinType::Quat).map_err(|e| rt::at_node(11, e))?);
            if ALL {
                f.set(Reg(11), Value::Quat(r11));
            }
            // node 12: get "p.quat"
            f.charge()?;
            let r12: Quat = rt::quat_of(&f.host_value(0, PinType::Quat).map_err(|e| rt::at_node(12, e))?);
            if ALL {
                f.set(Reg(12), Value::Quat(r12));
            }
            if !ALL { f.charge_n(4)?; }
            // node 10: QuatMul
            if ALL { f.charge()?; }
            let r10: Quat = r11 * r12;
            if ALL {
                f.set(Reg(10), Value::Quat(r10));
            }
            // node 9: QuatInverse
            if ALL { f.charge()?; }
            let r9: Quat = r10.inverse();
            if ALL {
                f.set(Reg(9), Value::Quat(r9));
            }
            // node 8: Break Quat
            if ALL { f.charge()?; }
            let r5: f64 = f64::from(r9.x);
            if ALL {
                f.set(Reg(5), Value::Float(r5));
            }
            let r6: f64 = f64::from(r9.y);
            if ALL {
                f.set(Reg(6), Value::Float(r6));
            }
            let r7: f64 = f64::from(r9.z);
            if ALL {
                f.set(Reg(7), Value::Float(r7));
            }
            let r8: f64 = f64::from(r9.w);
            if ALL {
                f.set(Reg(8), Value::Float(r8));
            }
            // node 7: set variable "v1"
            if ALL { f.charge()?; }
            f.store_var(1, Value::Float(r6)).map_err(|e| rt::at_node(7, e))?;
            if !ALL { f.charge_end(2, BlockId(0))?; }
            // node 7: Copy
            if ALL { f.charge()?; }
            let r4: f64 = r6;
            if ALL {
                f.set(Reg(4), Value::Float(r4));
            }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            return Ok(None)
        }
        1 => {
            // Block 1, from node 13.
            if !ALL { f.charge_n(3)?; }
            // node 16: Vec4Length
            if ALL { f.charge()?; }
            let r19: f64 = f64::from(Vec4::ZERO.length());
            if ALL {
                f.set(Reg(19), Value::Float(r19));
            }
            // node 17: Break Vec4
            if ALL { f.charge()?; }
            let r20: f64 = f64::from(Vec4::ZERO.x);
            if ALL {
                f.set(Reg(20), Value::Float(r20));
            }
            let r21: f64 = f64::from(Vec4::ZERO.y);
            if ALL {
                f.set(Reg(21), Value::Float(r21));
            }
            let r22: f64 = f64::from(Vec4::ZERO.z);
            if ALL {
                f.set(Reg(22), Value::Float(r22));
            }
            let r23: f64 = f64::from(Vec4::ZERO.w);
            if ALL {
                f.set(Reg(23), Value::Float(r23));
            }
            // node 19: get "p.vec2"
            if ALL { f.charge()?; }
            let r26: Vec2 = rt::vec2_of(&f.host_value(1, PinType::Vec2).map_err(|e| rt::at_node(19, e))?);
            if ALL {
                f.set(Reg(26), Value::Vec2(r26));
            }
            if !ALL { f.charge_n(2)?; }
            // node 18: Break Vec2
            if ALL { f.charge()?; }
            let r24: f64 = f64::from(r26.x);
            if ALL {
                f.set(Reg(24), Value::Float(r24));
            }
            let r25: f64 = f64::from(r26.y);
            if ALL {
                f.set(Reg(25), Value::Float(r25));
            }
            // node 11: get "p.quat"
            if ALL { f.charge()?; }
            let r11: Quat = rt::quat_of(&f.host_value(0, PinType::Quat).map_err(|e| rt::at_node(11, e))?);
            if ALL {
                f.set(Reg(11), Value::Quat(r11));
            }
            // node 12: get "p.quat"
            f.charge()?;
            let r12: Quat = rt::quat_of(&f.host_value(0, PinType::Quat).map_err(|e| rt::at_node(12, e))?);
            if ALL {
                f.set(Reg(12), Value::Quat(r12));
            }
            if !ALL { f.charge_n(6)?; }
            // node 10: QuatMul
            if ALL { f.charge()?; }
            let r10: Quat = r11 * r12;
            if ALL {
                f.set(Reg(10), Value::Quat(r10));
            }
            // node 9: QuatInverse
            if ALL { f.charge()?; }
            let r9: Quat = r10.inverse();
            if ALL {
                f.set(Reg(9), Value::Quat(r9));
            }
            // node 8: Break Quat
            if ALL { f.charge()?; }
            let r5: f64 = f64::from(r9.x);
            if ALL {
                f.set(Reg(5), Value::Float(r5));
            }
            let r6: f64 = f64::from(r9.y);
            if ALL {
                f.set(Reg(6), Value::Float(r6));
            }
            let r7: f64 = f64::from(r9.z);
            if ALL {
                f.set(Reg(7), Value::Float(r7));
            }
            let r8: f64 = f64::from(r9.w);
            if ALL {
                f.set(Reg(8), Value::Float(r8));
            }
            // node 15: Make Vec4
            if ALL { f.charge()?; }
            let r18: Vec4 = Vec4::new(r19 as f32, r23 as f32, r24 as f32, r7 as f32);
            if ALL {
                f.set(Reg(18), Value::Vec4(r18));
            }
            // node 14: Break Vec4
            if ALL { f.charge()?; }
            let r14: f64 = f64::from(r18.x);
            if ALL {
                f.set(Reg(14), Value::Float(r14));
            }
            let r15: f64 = f64::from(r18.y);
            if ALL {
                f.set(Reg(15), Value::Float(r15));
            }
            let r16: f64 = f64::from(r18.z);
            if ALL {
                f.set(Reg(16), Value::Float(r16));
            }
            let r17: f64 = f64::from(r18.w);
            if ALL {
                f.set(Reg(17), Value::Float(r17));
            }
            // node 13: set variable "v1"
            if ALL { f.charge()?; }
            f.store_var(1, Value::Float(r14)).map_err(|e| rt::at_node(13, e))?;
            if !ALL { f.charge_end(2, BlockId(1))?; }
            // node 13: Copy
            if ALL { f.charge()?; }
            let r13: f64 = r14;
            if ALL {
                f.set(Reg(13), Value::Float(r13));
            }
            f.end_block(BlockId(1));
            if ALL { f.charge()?; }
            // Block 2, from node 20.
            if !ALL { f.charge_n(2)?; }
            // node 21: variable "v2"
            if ALL { f.charge()?; }
            let r28: f64 = rt::float_of(&f.var(2).map_err(|e| rt::at_node(21, e))?);
            if ALL {
                f.set(Reg(28), Value::Float(r28));
            }
            // node 20: set variable "v0"
            if ALL { f.charge()?; }
            f.store_var(0, Value::Float(r28)).map_err(|e| rt::at_node(20, e))?;
            if !ALL { f.charge_end(2, BlockId(2))?; }
            // node 20: Copy
            if ALL { f.charge()?; }
            let r27: f64 = r28;
            if ALL {
                f.set(Reg(27), Value::Float(r27));
            }
            f.end_block(BlockId(2));
            if ALL { f.charge()?; }
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
