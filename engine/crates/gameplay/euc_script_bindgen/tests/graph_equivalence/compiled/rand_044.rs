//! Graph `rand_044` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x70e3a20bcc43ec64`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_044`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_044", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x70e3a20bcc43ec64;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Int(0),
            Value::Bool(false),
            Value::Entity(None),
            Value::Int(0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Transform(Transform::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Float(7.0),
            Value::Vec3(Vec3::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Vec4, Value::Vec4(Vec4::new(-1.0, 0.0, 0.0, 0.0)))
        .variable("v1", PinType::Vec3, Value::Vec3(Vec3::new(2.0, 2.0, 2.0)))
        .host_items(&["fx.count", "p.entity", "probe::twice", "p.transform", "p.quat", "p.float", "fx.mix"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(3)), &[])
        .entry(3, EntryEvent::Custom { name: "e1".to_string() }, Some(BlockId(4)), &[])
        .block(4)
        .block(5)
        .block(6)
        .block(9)
        .block(10)
        .block(14)
        .block(24)
        .block(25)
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::CallFunction("fx.count".to_string()))
        .capability(HostCapability::CallFunction("fx.mix".to_string()))
        .capability(HostCapability::CallFunction("probe::twice".to_string()))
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
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 4.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(f.sequence(&[None, Some(BlockId(1)), Some(BlockId(2))]))
}

/// Block 1, from node 5.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 5: call "fx.count"
    f.charge()?;
    f.host_call(0, &[], Some(Reg(0))).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(None)
}

/// Block 2, from node 6.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 8: get "p.entity"
    f.charge()?;
    f.host_get(1, Reg(2)).map_err(|e| rt::at_node(8, e))?;
    // node 7: EntityEq
    f.charge()?;
    let r1: bool = f.get(Reg(2)) == Value::Entity(None);
    if ALL {
        f.set(Reg(1), Value::Bool(r1));
    }
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(if r1 { None } else { None })
}

/// Block 3, from node 9.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 9: call "probe::twice"
    f.charge()?;
    f.host_call(2, &[], Some(Reg(3))).map_err(|e| rt::at_node(9, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 4, from node 10.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 13: Int to Float
    f.charge()?;
    let r24: f64 = f.float(Reg(0));
    if ALL {
        f.set(Reg(24), Value::Float(r24));
    }
    // node 13: FloatNeg
    f.charge()?;
    let r6: f64 = -r24;
    if ALL {
        f.set(Reg(6), Value::Float(r6));
    }
    // node 12: FloatNeg
    f.charge()?;
    let r5: f64 = -r6;
    if ALL {
        f.set(Reg(5), Value::Float(r5));
    }
    // node 11: Ne
    f.charge()?;
    let r4: bool = r5 != 7.0;
    if ALL {
        f.set(Reg(4), Value::Bool(r4));
    }
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(if r4 { Some(BlockId(5)) } else { Some(BlockId(7)) })
}

/// Block 5, from node 14.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 16: get "p.quat"
    f.charge()?;
    f.host_get(4, Reg(8)).map_err(|e| rt::at_node(16, e))?;
    // node 19: time
    f.charge()?;
    let r11: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(11), Value::Float(r11));
    }
    let r12: i64 = f.tick();
    if ALL {
        f.set(Reg(12), Value::Int(r12));
    }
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
    // node 18: Int to Float
    f.charge()?;
    let r28: f64 = rt::widen(r14);
    if ALL {
        f.set(Reg(28), Value::Float(r28));
    }
    // node 18: Make Quat
    f.charge()?;
    let r10: Quat = rt::quat_make(0.0, r11 as f32, r13 as f32, r28 as f32);
    if ALL {
        f.set(Reg(10), Value::Quat(r10));
    }
    // node 21: Int to Float
    f.charge()?;
    let r29: f64 = f.float(Reg(3));
    if ALL {
        f.set(Reg(29), Value::Float(r29));
    }
    // node 22: get "p.float"
    f.charge()?;
    f.host_get(5, Reg(16)).map_err(|e| rt::at_node(22, e))?;
    // node 23: get "p.float"
    f.charge()?;
    f.host_get(5, Reg(17)).map_err(|e| rt::at_node(23, e))?;
    // node 21: MakeVec3
    f.charge()?;
    let r15: Vec3 = Vec3::new(r29 as f32, f.float(Reg(16)) as f32, f.float(Reg(17)) as f32);
    if ALL {
        f.set(Reg(15), Value::Vec3(r15));
    }
    // node 17: QuatRotate
    f.charge()?;
    let r9: Vec3 = r10.rotate(r15);
    if ALL {
        f.set(Reg(9), Value::Vec3(r9));
    }
    // node 15: Make Transform
    f.charge()?;
    let r7: Transform = Transform { translation: Vec3::ZERO, rotation: f.quat(Reg(8)), scale: r9 };
    if ALL {
        f.set(Reg(7), Value::Transform(r7));
    }
    // node 14: set "p.transform"
    f.charge()?;
    f.host_set(3, Value::Transform(r7)).map_err(|e| rt::at_node(14, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 24.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 24: call "fx.count"
    f.charge()?;
    f.host_call(0, &[], Some(Reg(18))).map_err(|e| rt::at_node(24, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(None)
}

/// Block 7, from node 25.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 26: time
    f.charge()?;
    let r20: f64 = f.game_seconds();
    if ALL {
        f.set(Reg(20), Value::Float(r20));
    }
    let r21: i64 = f.tick();
    if ALL {
        f.set(Reg(21), Value::Int(r21));
    }
    // node 27: get "p.float"
    f.charge()?;
    f.host_get(5, Reg(22)).map_err(|e| rt::at_node(27, e))?;
    // node 25: call "fx.mix"
    f.charge()?;
    f.host_call(6, &[Value::Int(r21), f.get(Reg(22))], Some(Reg(19))).map_err(|e| rt::at_node(25, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(None)
}
