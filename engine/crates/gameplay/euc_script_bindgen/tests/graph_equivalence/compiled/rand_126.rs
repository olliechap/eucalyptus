//! Graph `rand_126` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x72a07ea65fb1459a`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_126`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_126", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x72a07ea65fb1459a;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(300),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.5),
        ])
        .variable("v0", PinType::Quat, Value::Quat(Quat { x: 0.0, y: 0.0, z: 1.0, w: 0.0 }))
        .variable("v1", PinType::Vec2, Value::Vec2(Vec2::new(-3.25, -1.0)))
        .variable("v2", PinType::Int, Value::Int(2147483648))
        .variable("v3", PinType::Float, Value::Float(2.25))
        .host_items(&["probe::bump", "p.int", "p.bool", "p.vec2", "p.float"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(1)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(2)), &[])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(3)), &[])
        .block(5)
        .block(7)
        .block(15)
        .block(22)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
}

/// Runs a block; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0::<ALL>(f),
        1 => b1::<ALL>(f),
        2 => b2::<ALL>(f),
        3 => b3::<ALL>(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 6: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(3)).map_err(|e| rt::at_node(6, e))?;
    // node 5: set variable "v1"
    f.charge()?;
    f.store_var(1, f.get(Reg(3))).map_err(|e| rt::at_node(5, e))?;
    // node 5: Copy
    f.charge()?;
    f.set(Reg(2), f.get(Reg(3)));
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(None)
}

/// Block 1, from node 7.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 11: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(8)).map_err(|e| rt::at_node(11, e))?;
    // node 12: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(9)).map_err(|e| rt::at_node(12, e))?;
    // node 10: IntMul
    f.charge()?;
    let r7: i64 = i64::wrapping_mul(f.int(Reg(8)), f.int(Reg(9)));
    if ALL {
        f.set(Reg(7), Value::Int(r7));
    }
    // node 14: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(11)).map_err(|e| rt::at_node(14, e))?;
    // node 13: IntSub
    f.charge()?;
    let r10: i64 = i64::wrapping_sub(r7, f.int(Reg(11)));
    if ALL {
        f.set(Reg(10), Value::Int(r10));
    }
    // node 9: IntMul
    f.charge()?;
    let r6: i64 = i64::wrapping_mul(r7, r10);
    if ALL {
        f.set(Reg(6), Value::Int(r6));
    }
    // node 8: Int to Float
    f.charge()?;
    let r35: f64 = rt::widen(r6);
    if ALL {
        f.set(Reg(35), Value::Float(r35));
    }
    // node 8: FloatRound
    f.charge()?;
    let r5: i64 = rt::round_to_int(r35);
    if ALL {
        f.set(Reg(5), Value::Int(r5));
    }
    // node 7: call "probe::bump", directly
    f.charge()?;
    let a0 = r5;
    let a1 = 300;
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(7, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(7, rt::arg_failed("probe::bump", "tag", e)))?;
    let r4: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    if ALL {
        f.set(Reg(4), Value::Int(r4));
    }
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(None)
}

/// Block 2, from node 15.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 17: Break Quat
    f.charge()?;
    let r13: f64 = f64::from(Quat::IDENTITY.x);
    if ALL {
        f.set(Reg(13), Value::Float(r13));
    }
    let r14: f64 = f64::from(Quat::IDENTITY.y);
    if ALL {
        f.set(Reg(14), Value::Float(r14));
    }
    let r15: f64 = f64::from(Quat::IDENTITY.z);
    if ALL {
        f.set(Reg(15), Value::Float(r15));
    }
    let r16: f64 = f64::from(Quat::IDENTITY.w);
    if ALL {
        f.set(Reg(16), Value::Float(r16));
    }
    // node 20: get "p.vec2"
    f.charge()?;
    f.host_get(3, Reg(20)).map_err(|e| rt::at_node(20, e))?;
    // node 21: get "p.vec2"
    f.charge()?;
    f.host_get(3, Reg(21)).map_err(|e| rt::at_node(21, e))?;
    // node 19: Vec2Add
    f.charge()?;
    let r19: Vec2 = f.vec2(Reg(20)) + f.vec2(Reg(21));
    if ALL {
        f.set(Reg(19), Value::Vec2(r19));
    }
    // node 18: Break Vec2
    f.charge()?;
    let r17: f64 = f64::from(r19.x);
    if ALL {
        f.set(Reg(17), Value::Float(r17));
    }
    let r18: f64 = f64::from(r19.y);
    if ALL {
        f.set(Reg(18), Value::Float(r18));
    }
    // node 16: Gt
    f.charge()?;
    let r12: bool = r15 > r18;
    if ALL {
        f.set(Reg(12), Value::Bool(r12));
    }
    // node 15: set "p.bool"
    f.charge()?;
    f.host_set(2, Value::Bool(r12)).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 22.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 26: time
    f.charge()?;
    let r28: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(28), Value::Float(r28));
    }
    let r29: i64 = f.tick();
    if ALL {
        f.set(Reg(29), Value::Int(r29));
    }
    // node 27: time
    f.charge()?;
    let r30: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(30), Value::Float(r30));
    }
    let r31: i64 = f.tick();
    if ALL {
        f.set(Reg(31), Value::Int(r31));
    }
    // node 28: time
    f.charge()?;
    let r32: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(32), Value::Float(r32));
    }
    let r33: i64 = f.tick();
    if ALL {
        f.set(Reg(33), Value::Int(r33));
    }
    // node 25: Make Quat
    f.charge()?;
    let r27: Quat = rt::quat_make(0.5, r28 as f32, r30 as f32, r32 as f32);
    if ALL {
        f.set(Reg(27), Value::Quat(r27));
    }
    // node 24: Break Quat
    f.charge()?;
    let r23: f64 = f64::from(r27.x);
    if ALL {
        f.set(Reg(23), Value::Float(r23));
    }
    let r24: f64 = f64::from(r27.y);
    if ALL {
        f.set(Reg(24), Value::Float(r24));
    }
    let r25: f64 = f64::from(r27.z);
    if ALL {
        f.set(Reg(25), Value::Float(r25));
    }
    let r26: f64 = f64::from(r27.w);
    if ALL {
        f.set(Reg(26), Value::Float(r26));
    }
    // node 29: get "p.float"
    f.charge()?;
    f.host_get(4, Reg(34)).map_err(|e| rt::at_node(29, e))?;
    // node 23: FloatMin
    f.charge()?;
    let r22: f64 = rt::float_min(r26, f.float(Reg(34)));
    if ALL {
        f.set(Reg(22), Value::Float(r22));
    }
    // node 22: set "p.float"
    f.charge()?;
    f.host_set(4, Value::Float(r22)).map_err(|e| rt::at_node(22, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(None)
}
