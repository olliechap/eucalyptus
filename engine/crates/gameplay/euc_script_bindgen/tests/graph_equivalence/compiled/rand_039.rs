//! Graph `rand_039` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x96e84cda6e5a0349`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_039`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_039", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x96e84cda6e5a0349;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Int(0),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Entity(None),
        ])
        .variable("v0", PinType::Vec2, Value::Vec2(Vec2::new(1.0, 1.0)))
        .variable("v1", PinType::Vec4, Value::Vec4(Vec4::new(-3.25, 1.0, 0.5, 0.125)))
        .host_items(&["fx.mix", "probe::id", "p.int", "p.bool", "probe::bump", "p.float", "probe::twice", "p.vec4"])
        .events(&["e0", "e2"])
        .entry(1, EntryEvent::BeginPlay, None, &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::TriggerEnter { trigger: Some("t2".to_string()) }, None, &[Reg(2)])
        .entry(4, EntryEvent::Custom { name: "e0".to_string() }, None, &[])
        .block(5)
        .block(13)
        .block(14)
        .block(23)
        .block(24)
        .block(25)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
        .capability(HostCapability::EmitEvents)
}

/// Runs a block; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0::<ALL>(f),
        1 => b1::<ALL>(f),
        2 => b2::<ALL>(f),
        3 => b3::<ALL>(f),
        4 => b4::<ALL>(f),
        5 => b5::<ALL>(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 9: get "p.int"
    f.charge()?;
    f.host_get(2, Reg(7)).map_err(|e| rt::at_node(9, e))?;
    // node 10: get "p.bool"
    f.charge()?;
    f.host_get(3, Reg(8)).map_err(|e| rt::at_node(10, e))?;
    // node 8: call "probe::id", directly
    f.charge()?;
    let a0 = f.int(Reg(7));
    let a1 = f.boolean(Reg(8));
    f.direct_call();
    let r6: i64 = crate::probe::api::id(a0, a1);
    if ALL {
        f.set(Reg(6), Value::Int(r6));
    }
    // node 11: get "p.int"
    f.charge()?;
    f.host_get(2, Reg(9)).map_err(|e| rt::at_node(11, e))?;
    // node 7: IntMin
    f.charge()?;
    let r5: i64 = i64::min(r6, f.int(Reg(9)));
    if ALL {
        f.set(Reg(5), Value::Int(r5));
    }
    // node 12: get "p.int"
    f.charge()?;
    f.host_get(2, Reg(10)).map_err(|e| rt::at_node(12, e))?;
    // node 6: IntSub
    f.charge()?;
    let r4: i64 = i64::wrapping_sub(r5, f.int(Reg(10)));
    if ALL {
        f.set(Reg(4), Value::Int(r4));
    }
    // node 5: Int to Float
    f.charge()?;
    let r30: f64 = f.float(Reg(7));
    if ALL {
        f.set(Reg(30), Value::Float(r30));
    }
    // node 5: call "fx.mix"
    f.charge()?;
    f.host_call(0, &[Value::Int(r4), Value::Float(r30)], Some(Reg(3))).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 13.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 13: emit "e0"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(13, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 14.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 16: time
    f.charge()?;
    let r13: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(13), Value::Float(r13));
    }
    let r14: i64 = f.tick();
    if ALL {
        f.set(Reg(14), Value::Int(r14));
    }
    // node 19: get "p.float"
    f.charge()?;
    f.host_get(5, Reg(17)).map_err(|e| rt::at_node(19, e))?;
    // node 18: FloatFloor
    f.charge()?;
    let r16: i64 = rt::floor_to_int(f.float(Reg(17)));
    if ALL {
        f.set(Reg(16), Value::Int(r16));
    }
    // node 10: get "p.bool"
    f.charge()?;
    f.host_get(3, Reg(8)).map_err(|e| rt::at_node(10, e))?;
    // node 17: call "probe::id", directly
    f.charge()?;
    let a0 = r16;
    let a1 = f.boolean(Reg(8));
    f.direct_call();
    let r15: i64 = crate::probe::api::id(a0, a1);
    if ALL {
        f.set(Reg(15), Value::Int(r15));
    }
    // node 15: IntDiv
    f.charge()?;
    let r12: i64 = rt::int_div(r14, r15);
    if ALL {
        f.set(Reg(12), Value::Int(r12));
    }
    // node 11: get "p.int"
    f.charge()?;
    f.host_get(2, Reg(9)).map_err(|e| rt::at_node(11, e))?;
    // node 9: get "p.int"
    f.charge()?;
    f.host_get(2, Reg(7)).map_err(|e| rt::at_node(9, e))?;
    // node 8: call "probe::id", directly
    f.charge()?;
    let a0 = f.int(Reg(7));
    let a1 = f.boolean(Reg(8));
    f.direct_call();
    let r6: i64 = crate::probe::api::id(a0, a1);
    if ALL {
        f.set(Reg(6), Value::Int(r6));
    }
    // node 7: IntMin
    f.charge()?;
    let r5: i64 = i64::min(r6, f.int(Reg(9)));
    if ALL {
        f.set(Reg(5), Value::Int(r5));
    }
    // node 12: get "p.int"
    f.charge()?;
    f.host_get(2, Reg(10)).map_err(|e| rt::at_node(12, e))?;
    // node 6: IntSub
    f.charge()?;
    let r4: i64 = i64::wrapping_sub(r5, f.int(Reg(10)));
    if ALL {
        f.set(Reg(4), Value::Int(r4));
    }
    // node 21: IntMin
    f.charge()?;
    let r19: i64 = i64::min(f.int(Reg(9)), r4);
    if ALL {
        f.set(Reg(19), Value::Int(r19));
    }
    // node 22: EntityEq
    f.charge()?;
    let r20: bool = f.get(Reg(2)) == Value::Entity(None);
    if ALL {
        f.set(Reg(20), Value::Bool(r20));
    }
    // node 20: call "probe::id", directly
    f.charge()?;
    let a0 = r19;
    let a1 = r20;
    f.direct_call();
    let r18: i64 = crate::probe::api::id(a0, a1);
    if ALL {
        f.set(Reg(18), Value::Int(r18));
    }
    // node 14: call "probe::bump", directly
    f.charge()?;
    let a0 = r12;
    let a1 = r18;
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(14, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(14, rt::arg_failed("probe::bump", "tag", e)))?;
    let r11: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    if ALL {
        f.set(Reg(11), Value::Int(r11));
    }
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 23.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 23: emit "e2"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(23, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 24.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 24: call "probe::twice"
    f.charge()?;
    f.host_call(6, &[], Some(Reg(21))).map_err(|e| rt::at_node(24, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 25.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 29: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(26)).map_err(|e| rt::at_node(29, e))?;
    // node 30: get "p.vec4"
    f.charge()?;
    f.host_get(7, Reg(27)).map_err(|e| rt::at_node(30, e))?;
    // node 28: Vec4Add
    f.charge()?;
    let r25: Vec4 = f.vec4(Reg(26)) + f.vec4(Reg(27));
    if ALL {
        f.set(Reg(25), Value::Vec4(r25));
    }
    // node 31: get "p.vec4"
    f.charge()?;
    f.host_get(7, Reg(28)).map_err(|e| rt::at_node(31, e))?;
    // node 27: Vec4Sub
    f.charge()?;
    let r24: Vec4 = r25 - f.vec4(Reg(28));
    if ALL {
        f.set(Reg(24), Value::Vec4(r24));
    }
    // node 32: get "p.float"
    f.charge()?;
    f.host_get(5, Reg(29)).map_err(|e| rt::at_node(32, e))?;
    // node 26: Vec4Scale
    f.charge()?;
    let r23: Vec4 = r24 * f.float(Reg(29)) as f32;
    if ALL {
        f.set(Reg(23), Value::Vec4(r23));
    }
    // node 25: set variable "v1"
    f.charge()?;
    f.store_var(1, Value::Vec4(r23)).map_err(|e| rt::at_node(25, e))?;
    // node 25: Copy
    f.charge()?;
    let r22: Vec4 = r23;
    if ALL {
        f.set(Reg(22), Value::Vec4(r22));
    }
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}
