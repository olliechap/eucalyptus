//! Graph `rand_162` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xc193bce6b863cb03`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_162`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_162", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xc193bce6b863cb03;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Int(0),
            Value::Int(13),
            Value::Int(-1),
            Value::Int(0),
        ])
        .variable("v0", PinType::Vec2, Value::Vec2(Vec2::new(0.0, -1.0)))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .gate(6, true)
        .host_items(&["p.entity", "probe::pick", "probe::bump", "probe::id", "p.float", "p.bool", "p.vec2", "fx.fail", "p.int"])
        .events(&["e1", "e2"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::TriggerEnter { trigger: Some("t1".to_string()) }, Some(BlockId(6)), &[Reg(0)])
        .entry(3, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(10)), &[])
        .entry(4, EntryEvent::Custom { name: "e1".to_string() }, None, &[])
        .block(5)
        .block(6)
        .block(6)
        .block(6)
        .block(6)
        .block(7)
        .block(13)
        .block(25)
        .block(27)
        .block(28)
        .block(30)
        .block(37)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::id".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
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
        6 => b6::<ALL>(f),
        7 => b7::<ALL>(f),
        8 => b8::<ALL>(f),
        9 => b9::<ALL>(f),
        10 => b10::<ALL>(f),
        11 => b11::<ALL>(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 5: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 1, from node 6.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    f.gate(0, GateAction::Enter, Some(BlockId(5)))
}

/// Block 2, from node 6.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(2));
    f.charge()?;
    f.gate(0, GateAction::Open, Some(BlockId(5)))
}

/// Block 3, from node 6.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    f.gate(0, GateAction::Close, Some(BlockId(5)))
}

/// Block 4, from node 6.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    f.gate(0, GateAction::Toggle, Some(BlockId(5)))
}

/// Block 5, from node 7.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 10: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(3)).map_err(|e| rt::at_node(10, e))?;
    // node 11: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(4)).map_err(|e| rt::at_node(11, e))?;
    // node 9: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(3));
    let a1 = f.entity(Reg(4));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(9, rt::arg_failed("probe::pick", "b", e)))?;
    let r2: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(2), Value::Entity(r2));
    }
    // node 12: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(5)).map_err(|e| rt::at_node(12, e))?;
    // node 8: call "probe::pick", directly
    f.charge()?;
    let a0 = r2;
    let a1 = f.entity(Reg(5));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(8, rt::arg_failed("probe::pick", "b", e)))?;
    let r1: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(1), Value::Entity(r1));
    }
    // node 7: set "p.entity"
    f.charge()?;
    f.host_set(0, Value::Entity(r1)).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}

/// Block 6, from node 13.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 17: get "p.float"
    f.charge()?;
    f.host_get(4, Reg(10)).map_err(|e| rt::at_node(17, e))?;
    // node 16: FloatRound
    f.charge()?;
    let r9: i64 = rt::round_to_int(f.float(Reg(10)));
    if ALL {
        f.set(Reg(9), Value::Int(r9));
    }
    // node 19: get "p.float"
    f.charge()?;
    f.host_get(4, Reg(12)).map_err(|e| rt::at_node(19, e))?;
    // node 20: time
    f.charge()?;
    let r13: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(13), Value::Float(r13));
    }
    let r14: i64 = f.tick();
    if ALL {
        f.set(Reg(14), Value::Int(r14));
    }
    // node 18: Lt
    f.charge()?;
    let r11: bool = f.float(Reg(12)) < r13;
    if ALL {
        f.set(Reg(11), Value::Bool(r11));
    }
    // node 15: call "probe::id", directly
    f.charge()?;
    let a0 = r9;
    let a1 = r11;
    f.direct_call();
    let r8: i64 = crate::probe::api::id(a0, a1);
    if ALL {
        f.set(Reg(8), Value::Int(r8));
    }
    // node 14: IntRem
    f.charge()?;
    let r7: i64 = rt::int_rem(r8, 0);
    if ALL {
        f.set(Reg(7), Value::Int(r7));
    }
    // node 23: time
    f.charge()?;
    let r17: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(17), Value::Float(r17));
    }
    let r18: i64 = f.tick();
    if ALL {
        f.set(Reg(18), Value::Int(r18));
    }
    // node 24: IntMul
    f.charge()?;
    let r19: i64 = i64::wrapping_mul(13, -1);
    if ALL {
        f.set(Reg(19), Value::Int(r19));
    }
    // node 22: IntRem
    f.charge()?;
    let r16: i64 = rt::int_rem(r18, r19);
    if ALL {
        f.set(Reg(16), Value::Int(r16));
    }
    // node 21: IntDiv
    f.charge()?;
    let r15: i64 = rt::int_div(r8, r16);
    if ALL {
        f.set(Reg(15), Value::Int(r15));
    }
    // node 13: call "probe::bump", directly
    f.charge()?;
    let a0 = r7;
    let a1 = r15;
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(13, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(13, rt::arg_failed("probe::bump", "tag", e)))?;
    let r6: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    if ALL {
        f.set(Reg(6), Value::Int(r6));
    }
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 25.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 19: get "p.float"
    f.charge()?;
    f.host_get(4, Reg(12)).map_err(|e| rt::at_node(19, e))?;
    // node 20: time
    f.charge()?;
    let r13: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(13), Value::Float(r13));
    }
    let r14: i64 = f.tick();
    if ALL {
        f.set(Reg(14), Value::Int(r14));
    }
    // node 18: Lt
    f.charge()?;
    let r11: bool = f.float(Reg(12)) < r13;
    if ALL {
        f.set(Reg(11), Value::Bool(r11));
    }
    // node 26: BoolNot
    f.charge()?;
    let r20: bool = !r11;
    if ALL {
        f.set(Reg(20), Value::Bool(r20));
    }
    // node 25: set "p.bool"
    f.charge()?;
    f.host_set(5, Value::Bool(r20)).map_err(|e| rt::at_node(25, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 27.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 27: emit "e2"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(27, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 28.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 29: get "p.vec2"
    f.charge()?;
    f.host_get(6, Reg(22)).map_err(|e| rt::at_node(29, e))?;
    // node 28: set variable "v0"
    f.charge()?;
    f.store_var(0, f.get(Reg(22))).map_err(|e| rt::at_node(28, e))?;
    // node 28: Copy
    f.charge()?;
    f.set(Reg(21), f.get(Reg(22)));
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(None)
}

/// Block 10, from node 30.
fn b10<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 32: get "p.int"
    f.charge()?;
    f.host_get(8, Reg(25)).map_err(|e| rt::at_node(32, e))?;
    // node 35: time
    f.charge()?;
    let r28: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(28), Value::Float(r28));
    }
    let r29: i64 = f.tick();
    if ALL {
        f.set(Reg(29), Value::Int(r29));
    }
    // node 36: time
    f.charge()?;
    let r30: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(30), Value::Float(r30));
    }
    let r31: i64 = f.tick();
    if ALL {
        f.set(Reg(31), Value::Int(r31));
    }
    // node 34: IntMin
    f.charge()?;
    let r27: i64 = i64::min(r29, r31);
    if ALL {
        f.set(Reg(27), Value::Int(r27));
    }
    // node 33: IntMul
    f.charge()?;
    let r26: i64 = i64::wrapping_mul(0, r27);
    if ALL {
        f.set(Reg(26), Value::Int(r26));
    }
    // node 31: IntSub
    f.charge()?;
    let r24: i64 = i64::wrapping_sub(f.int(Reg(25)), r26);
    if ALL {
        f.set(Reg(24), Value::Int(r24));
    }
    // node 30: call "fx.fail"
    f.charge()?;
    f.host_call(7, &[Value::Int(r24)], Some(Reg(23))).map_err(|e| rt::at_node(30, e))?;
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(Some(BlockId(11)))
}

/// Block 11, from node 37.
fn b11<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 29: get "p.vec2"
    f.charge()?;
    f.host_get(6, Reg(22)).map_err(|e| rt::at_node(29, e))?;
    // node 39: get "p.float"
    f.charge()?;
    f.host_get(4, Reg(34)).map_err(|e| rt::at_node(39, e))?;
    // node 38: Vec2Scale
    f.charge()?;
    let r33: Vec2 = f.vec2(Reg(22)) * f.float(Reg(34)) as f32;
    if ALL {
        f.set(Reg(33), Value::Vec2(r33));
    }
    // node 37: set variable "v0"
    f.charge()?;
    f.store_var(0, Value::Vec2(r33)).map_err(|e| rt::at_node(37, e))?;
    // node 37: Copy
    f.charge()?;
    let r32: Vec2 = r33;
    if ALL {
        f.set(Reg(32), Value::Vec2(r32));
    }
    f.end_block(BlockId(11));
    f.charge()?;
    Ok(None)
}
