//! Graph `rand_160` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x1923d5482378f6fb`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_160`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_160", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x1923d5482378f6fb;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Bool(false),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Quat(Quat::IDENTITY),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(-0.0),
            Value::Int(i64::MIN),
            Value::Int(65536),
            Value::Float(-42.125),
            Value::Float(1e-7),
            Value::Int(-1),
        ])
        .variable("v0", PinType::Transform, Value::Transform(Transform { translation: Vec3::new(2.0, 1.0, 1.0), rotation: Quat { x: 0.0, y: 0.70710677, z: 0.0, w: 0.70710677 }, scale: Vec3::new(1.0, 2.0, 2.0) }))
        .variable("v1", PinType::Float, Value::Float(1e-7))
        .do_once(26, true)
        .host_items(&["p.vec4", "p.float", "p.quat", "probe::bump", "fx.wrong", "p.vec3", "probe::poke", "fx.fail"])
        .entry(1, EntryEvent::BeginPlay, Some(BlockId(0)), &[])
        .entry(2, EntryEvent::Custom { name: "e0".to_string() }, Some(BlockId(4)), &[])
        .block(3)
        .block(12)
        .block(18)
        .block(19)
        .block(24)
        .block(25)
        .block(26)
        .block(26)
        .block(27)
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
        .capability(HostCapability::CallFunction("fx.fail".to_string()))
        .capability(HostCapability::CallFunction("fx.wrong".to_string()))
        .capability(HostCapability::CallFunction("probe::bump".to_string()))
        .capability(HostCapability::CallFunction("probe::poke".to_string()))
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

/// Block 0, from node 3.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 7: get "p.vec4"
    f.charge()?;
    f.host_get(0, Reg(3)).map_err(|e| rt::at_node(7, e))?;
    // node 6: Vec4Scale
    f.charge()?;
    let r2: Vec4 = f.vec4(Reg(3)) * 0.0;
    if ALL {
        f.set(Reg(2), Value::Vec4(r2));
    }
    // node 5: Vec4Scale
    f.charge()?;
    let r1: Vec4 = r2 * -0.0;
    if ALL {
        f.set(Reg(1), Value::Vec4(r1));
    }
    // node 10: get "p.float"
    f.charge()?;
    f.host_get(1, Reg(6)).map_err(|e| rt::at_node(10, e))?;
    // node 11: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(7)).map_err(|e| rt::at_node(11, e))?;
    // node 9: FloatMul
    f.charge()?;
    let r5: f64 = rt::float_mul(f.float(Reg(6)), f.float(Reg(7)));
    if ALL {
        f.set(Reg(5), Value::Float(r5));
    }
    // node 8: FloatSub
    f.charge()?;
    let r4: f64 = rt::float_sub(r5, r5);
    if ALL {
        f.set(Reg(4), Value::Float(r4));
    }
    // node 4: Vec4Scale
    f.charge()?;
    let r0: Vec4 = r1 * r4 as f32;
    if ALL {
        f.set(Reg(0), Value::Vec4(r0));
    }
    // node 3: set "p.vec4"
    f.charge()?;
    f.host_set(0, Value::Vec4(r0)).map_err(|e| rt::at_node(3, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 12.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 11: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(7)).map_err(|e| rt::at_node(11, e))?;
    // node 16: get "p.quat"
    f.charge()?;
    f.host_get(2, Reg(14)).map_err(|e| rt::at_node(16, e))?;
    // node 15: Break Quat
    f.charge()?;
    let r10: f64 = f64::from(f.quat(Reg(14)).x);
    if ALL {
        f.set(Reg(10), Value::Float(r10));
    }
    let r11: f64 = f64::from(f.quat(Reg(14)).y);
    if ALL {
        f.set(Reg(11), Value::Float(r11));
    }
    let r12: f64 = f64::from(f.quat(Reg(14)).z);
    if ALL {
        f.set(Reg(12), Value::Float(r12));
    }
    let r13: f64 = f64::from(f.quat(Reg(14)).w);
    if ALL {
        f.set(Reg(13), Value::Float(r13));
    }
    // node 17: Break Quat
    f.charge()?;
    let r15: f64 = f64::from(f.quat(Reg(14)).x);
    if ALL {
        f.set(Reg(15), Value::Float(r15));
    }
    let r16: f64 = f64::from(f.quat(Reg(14)).y);
    if ALL {
        f.set(Reg(16), Value::Float(r16));
    }
    let r17: f64 = f64::from(f.quat(Reg(14)).z);
    if ALL {
        f.set(Reg(17), Value::Float(r17));
    }
    let r18: f64 = f64::from(f.quat(Reg(14)).w);
    if ALL {
        f.set(Reg(18), Value::Float(r18));
    }
    // node 14: FloatDiv
    f.charge()?;
    let r9: f64 = rt::float_div(r10, r16);
    if ALL {
        f.set(Reg(9), Value::Float(r9));
    }
    // node 13: Ge
    f.charge()?;
    let r8: bool = f.float(Reg(7)) >= r9;
    if ALL {
        f.set(Reg(8), Value::Bool(r8));
    }
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(if r8 { Some(BlockId(2)) } else { Some(BlockId(3)) })
}

/// Block 2, from node 18.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 18: call "probe::bump", directly
    f.charge()?;
    let a0 = i64::MIN;
    let a1 = 65536;
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(18, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(18, rt::arg_failed("probe::bump", "tag", e)))?;
    let r19: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    if ALL {
        f.set(Reg(19), Value::Int(r19));
    }
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 19.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 23: get "p.vec3"
    f.charge()?;
    f.host_get(5, Reg(27)).map_err(|e| rt::at_node(23, e))?;
    // node 22: Vec3Add
    f.charge()?;
    let r26: Vec3 = f.vec3(Reg(27)) + f.vec3(Reg(27));
    if ALL {
        f.set(Reg(26), Value::Vec3(r26));
    }
    // node 21: QuatFromAxisAngle
    f.charge()?;
    let r25: Quat = rt::quat_from_axis_angle(r26, -42.125);
    if ALL {
        f.set(Reg(25), Value::Quat(r25));
    }
    // node 20: Break Quat
    f.charge()?;
    let r21: f64 = f64::from(r25.x);
    if ALL {
        f.set(Reg(21), Value::Float(r21));
    }
    let r22: f64 = f64::from(r25.y);
    if ALL {
        f.set(Reg(22), Value::Float(r22));
    }
    let r23: f64 = f64::from(r25.z);
    if ALL {
        f.set(Reg(23), Value::Float(r23));
    }
    let r24: f64 = f64::from(r25.w);
    if ALL {
        f.set(Reg(24), Value::Float(r24));
    }
    // node 19: call "fx.wrong"
    f.charge()?;
    f.host_call(4, &[Value::Float(r21)], Some(Reg(20))).map_err(|e| rt::at_node(19, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(None)
}

/// Block 4, from node 24.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 24: call "probe::poke", directly
    f.charge()?;
    let cx = f.direct_call();
    crate::probe::api::poke(rt::lend_mut(cx));
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 25.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 25: set "p.float"
    f.charge()?;
    f.host_set(1, Value::Float(1e-7)).map_err(|e| rt::at_node(25, e))?;
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 26.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(6));
    f.charge()?;
    f.do_once(0, false, Some(BlockId(8)))
}

/// Block 7, from node 26.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(7));
    f.charge()?;
    f.do_once(0, true, Some(BlockId(8)))
}

/// Block 8, from node 27.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 27: call "fx.fail"
    f.charge()?;
    f.host_call(7, &[Value::Int(-1)], Some(Reg(28))).map_err(|e| rt::at_node(27, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(None)
}
