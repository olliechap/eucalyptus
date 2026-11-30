//! Graph `rand_169` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x1562843dc63b84be`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_169`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_169", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x1562843dc63b84be;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Int(0),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Bool(false),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Int(0),
            Value::Int(0),
            Value::Bool(false),
            Value::Entity(None),
            Value::Entity(None),
            Value::Vec4(Vec4::new(1.0, -1.0, 1.0, 10.0)),
            Value::Bool(false),
            Value::Float(1e-7),
        ])
        .variable("v0", PinType::Vec2, Value::Vec2(Vec2::new(2.0, -3.25)))
        .do_once(30, false)
        .host_items(&["fx.note", "p.transform", "fx.count", "probe::tag", "probe::pick", "p.entity", "p.vec2", "fx.fail", "p.bool"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Tick, Some(BlockId(3)), &[Reg(0), Reg(1)])
        .entry(3, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(4)), &[])
        .block(4)
        .block(8)
        .block(9)
        .block(22)
        .block(25)
        .block(27)
        .block(29)
        .block(30)
        .block(30)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("fx.note".to_string()))
        .capability(HostCapability::CallFunction("probe::pick".to_string()))
        .capability(HostCapability::CallFunction("probe::tag".to_string()))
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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 7: get "p.transform"
    f.charge()?;
    f.host_get(1, Reg(6)).map_err(|e| rt::at_node(7, e))?;
    // node 6: TransformMul
    f.charge()?;
    let r5: Transform = f.transform(Reg(6)).mul_transform(&f.transform(Reg(6)));
    if ALL {
        f.set(Reg(5), Value::Transform(r5));
    }
    // node 5: Break Transform
    f.charge()?;
    let r2: Vec3 = r5.translation;
    if ALL {
        f.set(Reg(2), Value::Vec3(r2));
    }
    let r3: Quat = r5.rotation;
    if ALL {
        f.set(Reg(3), Value::Quat(r3));
    }
    let r4: Vec3 = r5.scale;
    if ALL {
        f.set(Reg(4), Value::Vec3(r4));
    }
    // node 4: call "fx.note"
    f.charge()?;
    f.host_call(0, &[Value::Entity(None), Value::Vec3(r4)], None).map_err(|e| rt::at_node(4, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 8.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 8: call "fx.count"
    f.charge()?;
    f.host_call(2, &[], Some(Reg(7))).map_err(|e| rt::at_node(8, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 9.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 13: get "p.entity"
    f.charge()?;
    f.host_get(5, Reg(12)).map_err(|e| rt::at_node(13, e))?;
    // node 12: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(12));
    let a1 = None;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(12, rt::arg_failed("probe::pick", "b", e)))?;
    let r11: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(11), Value::Entity(r11));
    }
    // node 14: get "p.entity"
    f.charge()?;
    f.host_get(5, Reg(13)).map_err(|e| rt::at_node(14, e))?;
    // node 11: call "probe::pick", directly
    f.charge()?;
    let a0 = r11;
    let a1 = f.entity(Reg(13));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(11, rt::arg_failed("probe::pick", "b", e)))?;
    let r10: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(10), Value::Entity(r10));
    }
    // node 16: call "probe::pick", directly
    f.charge()?;
    let a0 = r10;
    let a1 = f.entity(Reg(12));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(16, rt::arg_failed("probe::pick", "b", e)))?;
    let r15: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(15), Value::Entity(r15));
    }
    // node 15: call "probe::pick", directly
    f.charge()?;
    let a0 = r15;
    let a1 = r10;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(15, rt::arg_failed("probe::pick", "b", e)))?;
    let r14: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(14), Value::Entity(r14));
    }
    // node 10: call "probe::pick", directly
    f.charge()?;
    let a0 = r10;
    let a1 = r14;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(10, rt::arg_failed("probe::pick", "b", e)))?;
    let r9: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    if ALL {
        f.set(Reg(9), Value::Entity(r9));
    }
    // node 20: get "p.vec2"
    f.charge()?;
    f.host_get(6, Reg(20)).map_err(|e| rt::at_node(20, e))?;
    // node 19: Break Vec2
    f.charge()?;
    let r18: f64 = f64::from(f.vec2(Reg(20)).x);
    if ALL {
        f.set(Reg(18), Value::Float(r18));
    }
    let r19: f64 = f64::from(f.vec2(Reg(20)).y);
    if ALL {
        f.set(Reg(19), Value::Float(r19));
    }
    // node 21: Break Vec4
    f.charge()?;
    let r21: f64 = f64::from(Vec4::new(1.0, -1.0, 1.0, 10.0).x);
    if ALL {
        f.set(Reg(21), Value::Float(r21));
    }
    let r22: f64 = f64::from(Vec4::new(1.0, -1.0, 1.0, 10.0).y);
    if ALL {
        f.set(Reg(22), Value::Float(r22));
    }
    let r23: f64 = f64::from(Vec4::new(1.0, -1.0, 1.0, 10.0).z);
    if ALL {
        f.set(Reg(23), Value::Float(r23));
    }
    let r24: f64 = f64::from(Vec4::new(1.0, -1.0, 1.0, 10.0).w);
    if ALL {
        f.set(Reg(24), Value::Float(r24));
    }
    // node 18: Le
    f.charge()?;
    let r17: bool = r18 <= r23;
    if ALL {
        f.set(Reg(17), Value::Bool(r17));
    }
    // node 17: BoolAnd
    f.charge()?;
    let r16: bool = r17 && false;
    if ALL {
        f.set(Reg(16), Value::Bool(r16));
    }
    // node 9: call "probe::tag", directly
    f.charge()?;
    let a0 = r9;
    let a1 = r16;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(9, rt::arg_failed("probe::tag", "e", e)))?;
    let r8: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    if ALL {
        f.set(Reg(8), Value::Entity(r8));
    }
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 22.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 24: get "p.transform"
    f.charge()?;
    f.host_get(1, Reg(26)).map_err(|e| rt::at_node(24, e))?;
    // node 23: TransformInverse
    f.charge()?;
    let r25: Transform = f.transform(Reg(26)).inverse();
    if ALL {
        f.set(Reg(25), Value::Transform(r25));
    }
    // node 22: set "p.transform"
    f.charge()?;
    f.host_set(1, Value::Transform(r25)).map_err(|e| rt::at_node(22, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 4, from node 25.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 26: FloatRound
    f.charge()?;
    let r28: i64 = rt::round_to_int(1e-7);
    if ALL {
        f.set(Reg(28), Value::Int(r28));
    }
    // node 25: call "fx.fail"
    f.charge()?;
    f.host_call(7, &[Value::Int(r28)], Some(Reg(27))).map_err(|e| rt::at_node(25, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 27.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 28: get "p.bool"
    f.charge()?;
    f.host_get(8, Reg(29)).map_err(|e| rt::at_node(28, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(if f.boolean(Reg(29)) { Some(BlockId(6)) } else { Some(BlockId(8)) })
}

/// Block 6, from node 29.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(f.sequence(&[None, None]))
}

/// Block 7, from node 30.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.do_once(0, false, None)
}

/// Block 8, from node 30.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(8));
    f.charge()?;
    f.do_once(0, true, None)
}
