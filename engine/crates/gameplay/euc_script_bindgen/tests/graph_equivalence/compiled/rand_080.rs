//! Graph `rand_080` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xcc874b187a915543`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_080`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_080", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xcc874b187a915543;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Entity(None),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Int(5000000000),
            Value::Float(1234.5678),
            Value::Float(0.0),
            Value::Float(0.5),
            Value::Vec2(Vec2::new(0.5, 0.0)),
            Value::Float(0.5),
            Value::Vec2(Vec2::new(0.5, 0.0)),
            Value::Vec2(Vec2::ZERO),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::new(0.0, 0.125, 0.5, -1.0)))
        .variable("v1", PinType::Transform, Value::Transform(Transform::IDENTITY))
        .variable("v2", PinType::Int, Value::Int(5))
        .variable("v3", PinType::Float, Value::Float(2.25))
        .host_items(&["fx.wrong", "probe::scaled", "p.vec2", "p.bool", "p.vec3", "p.quat", "fx.count", "probe::tag", "p.entity", "p.vec4", "probe::poke"])
        .events(&["e1", "e0"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::TriggerEnter { trigger: None }, Some(BlockId(3)), &[Reg(0)])
        .entry(3, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(7)), &[])
        .block(4)
        .block(5)
        .block(8)
        .block(15)
        .block(24)
        .block(25)
        .block(27)
        .block(28)
        .block(29)
        .block(32)
        .block(33)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
        .capability(HostCapability::CallFunction("probe::scaled".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 4: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(4, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 5.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 7: time
    f.charge()?;
    let r3: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(3), Value::Float(r3));
    }
    let r4: i64 = f.tick();
    if ALL {
        f.set(Reg(4), Value::Int(r4));
    }
    // node 6: IntMax
    f.charge()?;
    let r2: i64 = i64::max(r4, r4);
    if ALL {
        f.set(Reg(2), Value::Int(r2));
    }
    // node 5: set variable "v2"
    f.charge()?;
    f.store_var(2, Value::Int(r2)).map_err(|e| rt::at_node(5, e))?;
    // node 5: Copy
    f.charge()?;
    let r1: i64 = r2;
    if ALL {
        f.set(Reg(1), Value::Int(r1));
    }
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 8.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 11: call "probe::scaled", directly
    f.charge()?;
    let a0 = 5000000000;
    let a1 = 1234.5678;
    let cx = f.direct_call();
    let a0 = rt::arg_i32(a0).map_err(|e| rt::at_node(11, rt::arg_failed("probe::scaled", "n", e)))?;
    let a1 = a1 as f32;
    let r8: f64 = f64::from(crate::probe::api::scaled(rt::lend(&*cx), a0, a1));
    if ALL {
        f.set(Reg(8), Value::Float(r8));
    }
    // node 13: get "p.vec2"
    f.charge()?;
    f.host_get(2, Reg(11)).map_err(|e| rt::at_node(13, e))?;
    // node 12: Break Vec2
    f.charge()?;
    let r9: f64 = f64::from(f.vec2(Reg(11)).x);
    if ALL {
        f.set(Reg(9), Value::Float(r9));
    }
    let r10: f64 = f64::from(f.vec2(Reg(11)).y);
    if ALL {
        f.set(Reg(10), Value::Float(r10));
    }
    // node 10: Make Vec4
    f.charge()?;
    let r7: Vec4 = Vec4::new(r8 as f32, r10 as f32, 0.0, r9 as f32);
    if ALL {
        f.set(Reg(7), Value::Vec4(r7));
    }
    // node 14: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(12)).map_err(|e| rt::at_node(14, e))?;
    // node 9: Vec4Dot
    f.charge()?;
    let r6: f64 = f64::from(r7.dot(f.vec4(Reg(12))));
    if ALL {
        f.set(Reg(6), Value::Float(r6));
    }
    // node 8: call "fx.wrong"
    f.charge()?;
    f.host_call(0, &[Value::Float(r6)], Some(Reg(5))).map_err(|e| rt::at_node(8, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 15.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 19: get "p.vec3"
    f.charge()?;
    f.host_get(4, Reg(18)).map_err(|e| rt::at_node(19, e))?;
    // node 18: BreakVec3
    f.charge()?;
    let r15: f64 = f64::from(f.vec3(Reg(18)).x);
    if ALL {
        f.set(Reg(15), Value::Float(r15));
    }
    let r16: f64 = f64::from(f.vec3(Reg(18)).y);
    if ALL {
        f.set(Reg(16), Value::Float(r16));
    }
    let r17: f64 = f64::from(f.vec3(Reg(18)).z);
    if ALL {
        f.set(Reg(17), Value::Float(r17));
    }
    // node 17: FloatSub
    f.charge()?;
    let r14: f64 = rt::float_sub(0.5, r17);
    if ALL {
        f.set(Reg(14), Value::Float(r14));
    }
    // node 21: Break Vec2
    f.charge()?;
    let r20: f64 = f64::from(Vec2::new(0.5, 0.0).x);
    if ALL {
        f.set(Reg(20), Value::Float(r20));
    }
    let r21: f64 = f64::from(Vec2::new(0.5, 0.0).y);
    if ALL {
        f.set(Reg(21), Value::Float(r21));
    }
    // node 23: get "p.quat"
    f.charge()?;
    f.host_get(5, Reg(26)).map_err(|e| rt::at_node(23, e))?;
    // node 22: Break Quat
    f.charge()?;
    let r22: f64 = f64::from(f.quat(Reg(26)).x);
    if ALL {
        f.set(Reg(22), Value::Float(r22));
    }
    let r23: f64 = f64::from(f.quat(Reg(26)).y);
    if ALL {
        f.set(Reg(23), Value::Float(r23));
    }
    let r24: f64 = f64::from(f.quat(Reg(26)).z);
    if ALL {
        f.set(Reg(24), Value::Float(r24));
    }
    let r25: f64 = f64::from(f.quat(Reg(26)).w);
    if ALL {
        f.set(Reg(25), Value::Float(r25));
    }
    // node 20: FloatSub
    f.charge()?;
    let r19: f64 = rt::float_sub(r20, r23);
    if ALL {
        f.set(Reg(19), Value::Float(r19));
    }
    // node 16: Lt
    f.charge()?;
    let r13: bool = r14 < r19;
    if ALL {
        f.set(Reg(13), Value::Bool(r13));
    }
    // node 15: set "p.bool"
    f.charge()?;
    f.host_set(3, Value::Bool(r13)).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 24.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 24: call "fx.count"
    f.charge()?;
    f.host_call(6, &[], Some(Reg(27))).map_err(|e| rt::at_node(24, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 25.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 26: get "p.entity"
    f.charge()?;
    f.host_get(8, Reg(29)).map_err(|e| rt::at_node(26, e))?;
    // node 19: get "p.vec3"
    f.charge()?;
    f.host_get(4, Reg(18)).map_err(|e| rt::at_node(19, e))?;
    // node 18: BreakVec3
    f.charge()?;
    let r15: f64 = f64::from(f.vec3(Reg(18)).x);
    if ALL {
        f.set(Reg(15), Value::Float(r15));
    }
    let r16: f64 = f64::from(f.vec3(Reg(18)).y);
    if ALL {
        f.set(Reg(16), Value::Float(r16));
    }
    let r17: f64 = f64::from(f.vec3(Reg(18)).z);
    if ALL {
        f.set(Reg(17), Value::Float(r17));
    }
    // node 17: FloatSub
    f.charge()?;
    let r14: f64 = rt::float_sub(0.5, r17);
    if ALL {
        f.set(Reg(14), Value::Float(r14));
    }
    // node 21: Break Vec2
    f.charge()?;
    let r20: f64 = f64::from(Vec2::new(0.5, 0.0).x);
    if ALL {
        f.set(Reg(20), Value::Float(r20));
    }
    let r21: f64 = f64::from(Vec2::new(0.5, 0.0).y);
    if ALL {
        f.set(Reg(21), Value::Float(r21));
    }
    // node 23: get "p.quat"
    f.charge()?;
    f.host_get(5, Reg(26)).map_err(|e| rt::at_node(23, e))?;
    // node 22: Break Quat
    f.charge()?;
    let r22: f64 = f64::from(f.quat(Reg(26)).x);
    if ALL {
        f.set(Reg(22), Value::Float(r22));
    }
    let r23: f64 = f64::from(f.quat(Reg(26)).y);
    if ALL {
        f.set(Reg(23), Value::Float(r23));
    }
    let r24: f64 = f64::from(f.quat(Reg(26)).z);
    if ALL {
        f.set(Reg(24), Value::Float(r24));
    }
    let r25: f64 = f64::from(f.quat(Reg(26)).w);
    if ALL {
        f.set(Reg(25), Value::Float(r25));
    }
    // node 20: FloatSub
    f.charge()?;
    let r19: f64 = rt::float_sub(r20, r23);
    if ALL {
        f.set(Reg(19), Value::Float(r19));
    }
    // node 16: Lt
    f.charge()?;
    let r13: bool = r14 < r19;
    if ALL {
        f.set(Reg(13), Value::Bool(r13));
    }
    // node 25: call "probe::tag", directly
    f.charge()?;
    let a0 = f.entity(Reg(29));
    let a1 = r13;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(25, rt::arg_failed("probe::tag", "e", e)))?;
    let r28: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    if ALL {
        f.set(Reg(28), Value::Entity(r28));
    }
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 27.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 14: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(12)).map_err(|e| rt::at_node(14, e))?;
    // node 27: set "p.vec4"
    f.charge()?;
    f.host_set(9, f.get(Reg(12))).map_err(|e| rt::at_node(27, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}

/// Block 7, from node 28.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 28: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(28, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 29.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 31: get "p.vec2"
    f.charge()?;
    f.host_get(2, Reg(32)).map_err(|e| rt::at_node(31, e))?;
    // node 30: Vec2Dot
    f.charge()?;
    let r31: f64 = f64::from(f.vec2(Reg(32)).dot(Vec2::ZERO));
    if ALL {
        f.set(Reg(31), Value::Float(r31));
    }
    // node 29: set variable "v3"
    f.charge()?;
    f.store_var(3, Value::Float(r31)).map_err(|e| rt::at_node(29, e))?;
    // node 29: Copy
    f.charge()?;
    let r30: f64 = r31;
    if ALL {
        f.set(Reg(30), Value::Float(r30));
    }
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 32.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 32: emit "e0"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(32, e))?;
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(Some(BlockId(10)))
}

/// Block 10, from node 33.
fn b10<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 33: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(None)
}
