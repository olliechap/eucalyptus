//! Graph `rand_117` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x0568cd0731dcd481`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_117`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_117", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x0568cd0731dcd481;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        2 => b2(f),
        3 => b3(f),
        4 => b4(f),
        5 => b5(f),
        6 => b6(f),
        7 => b7(f),
        8 => b8(f),
        9 => b9(f),
        10 => b10(f),
        11 => b11(f),
        12 => b12(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 6.
fn b0(f: &mut F<'_>) -> Step {
    // node 6: emit "e1"
    f.charge()?;
    f.emit(0).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 7.
fn b1(f: &mut F<'_>) -> Step {
    // node 9: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(5)).map_err(|e| rt::at_node(9, e))?;
    // node 8: call "probe::pick", directly
    f.charge()?;
    let a0 = f.entity(Reg(5));
    let a1 = None;
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(8, rt::arg_failed("probe::pick", "b", e)))?;
    let r4: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(4), Value::Entity(r4));
    // node 7: set "p.entity"
    f.charge()?;
    f.host_set(0, Value::Entity(r4)).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 10.
fn b2(f: &mut F<'_>) -> Step {
    // node 12: get "p.int"
    f.charge()?;
    f.host_get(2, Reg(7)).map_err(|e| rt::at_node(12, e))?;
    // node 11: IntRem
    f.charge()?;
    let r6: i64 = rt::int_rem(f.int(Reg(1)), f.int(Reg(7)));
    f.set(Reg(6), Value::Int(r6));
    // node 10: set "p.int"
    f.charge()?;
    f.host_set(2, Value::Int(r6)).map_err(|e| rt::at_node(10, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 13.
fn b3(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(4)), None, Some(BlockId(6))]))
}

/// Block 4, from node 14.
fn b4(f: &mut F<'_>) -> Step {
    // node 12: get "p.int"
    f.charge()?;
    f.host_get(2, Reg(7)).map_err(|e| rt::at_node(12, e))?;
    // node 16: IntDiv
    f.charge()?;
    let r10: i64 = rt::int_div(-5, f.int(Reg(7)));
    f.set(Reg(10), Value::Int(r10));
    // node 19: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(13)).map_err(|e| rt::at_node(19, e))?;
    // node 20: time
    f.charge()?;
    let r14: f64 = f.game_seconds();
    f.set(Reg(14), Value::Float(r14));
    let r15: i64 = f.tick();
    f.set(Reg(15), Value::Int(r15));
    // node 18: IntMin
    f.charge()?;
    let r12: i64 = i64::min(f.int(Reg(13)), r15);
    f.set(Reg(12), Value::Int(r12));
    // node 17: IntAdd
    f.charge()?;
    let r11: i64 = i64::wrapping_add(r12, f.int(Reg(1)));
    f.set(Reg(11), Value::Int(r11));
    // node 15: IntMin
    f.charge()?;
    let r9: i64 = i64::min(r10, r11);
    f.set(Reg(9), Value::Int(r9));
    // node 14: call "probe::bump", directly
    f.charge()?;
    let a0 = r9;
    let a1 = 1;
    let cx = f.direct_call();
    let a0 = rt::arg_u8(a0).map_err(|e| rt::at_node(14, rt::arg_failed("probe::bump", "by", e)))?;
    let a1 = rt::arg_u16(a1).map_err(|e| rt::at_node(14, rt::arg_failed("probe::bump", "tag", e)))?;
    let r8: i64 = i64::from(crate::probe::api::bump(rt::lend_mut(cx), a0, a1));
    f.set(Reg(8), Value::Int(r8));
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 21.
fn b5(f: &mut F<'_>) -> Step {
    // node 25: get "p.vec4"
    f.charge()?;
    f.host_get(4, Reg(23)).map_err(|e| rt::at_node(25, e))?;
    // node 24: Break Vec4
    f.charge()?;
    let r19: f64 = f64::from(f.vec4(Reg(23)).x);
    f.set(Reg(19), Value::Float(r19));
    let r20: f64 = f64::from(f.vec4(Reg(23)).y);
    f.set(Reg(20), Value::Float(r20));
    let r21: f64 = f64::from(f.vec4(Reg(23)).z);
    f.set(Reg(21), Value::Float(r21));
    let r22: f64 = f64::from(f.vec4(Reg(23)).w);
    f.set(Reg(22), Value::Float(r22));
    // node 23: Ne
    f.charge()?;
    let r18: bool = r21 != 0.1;
    f.set(Reg(18), Value::Bool(r18));
    // node 22: BoolNot
    f.charge()?;
    let r17: bool = !r18;
    f.set(Reg(17), Value::Bool(r17));
    // node 21: set variable "v1"
    f.charge()?;
    f.store_var(1, Value::Bool(r17)).map_err(|e| rt::at_node(21, e))?;
    // node 21: Copy
    f.charge()?;
    let r16: bool = r17;
    f.set(Reg(16), Value::Bool(r16));
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(None)
}

/// Block 6, from node 26.
fn b6(f: &mut F<'_>) -> Step {
    // node 26: emit "e2"
    f.charge()?;
    f.emit(1).map_err(|e| rt::at_node(26, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 27.
fn b7(f: &mut F<'_>) -> Step {
    // node 27: call "fx.count"
    f.charge()?;
    f.host_call(5, &[], Some(Reg(24))).map_err(|e| rt::at_node(27, e))?;
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(None)
}

/// Block 8, from node 28.
fn b8(f: &mut F<'_>) -> Step {
    // node 28: call "probe::twice"
    f.charge()?;
    f.host_call(6, &[], Some(Reg(25))).map_err(|e| rt::at_node(28, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 29.
fn b9(f: &mut F<'_>) -> Step {
    // node 31: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(27)).map_err(|e| rt::at_node(31, e))?;
    // node 30: call "probe::pick", directly
    f.charge()?;
    let a0 = None;
    let a1 = f.entity(Reg(27));
    f.direct_call();
    let a1 = rt::arg_entity(a1).map_err(|e| rt::at_node(30, rt::arg_failed("probe::pick", "b", e)))?;
    let r26: Option<Entity> = Some(crate::probe::api::pick(a0, a1));
    f.set(Reg(26), Value::Entity(r26));
    // node 29: set "p.entity"
    f.charge()?;
    f.host_set(0, Value::Entity(r26)).map_err(|e| rt::at_node(29, e))?;
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(Some(BlockId(10)))
}

/// Block 10, from node 32.
fn b10(f: &mut F<'_>) -> Step {
    // node 32: call "fx.count"
    f.charge()?;
    f.host_call(5, &[], Some(Reg(28))).map_err(|e| rt::at_node(32, e))?;
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(Some(BlockId(11)))
}

/// Block 11, from node 33.
fn b11(f: &mut F<'_>) -> Step {
    // node 35: Break Quat
    f.charge()?;
    let r31: f64 = f64::from(Quat::IDENTITY.x);
    f.set(Reg(31), Value::Float(r31));
    let r32: f64 = f64::from(Quat::IDENTITY.y);
    f.set(Reg(32), Value::Float(r32));
    let r33: f64 = f64::from(Quat::IDENTITY.z);
    f.set(Reg(33), Value::Float(r33));
    let r34: f64 = f64::from(Quat::IDENTITY.w);
    f.set(Reg(34), Value::Float(r34));
    // node 34: Ne
    f.charge()?;
    let r30: bool = r32 != 0.001;
    f.set(Reg(30), Value::Bool(r30));
    // node 33: set variable "v1"
    f.charge()?;
    f.store_var(1, Value::Bool(r30)).map_err(|e| rt::at_node(33, e))?;
    // node 33: Copy
    f.charge()?;
    let r29: bool = r30;
    f.set(Reg(29), Value::Bool(r29));
    f.end_block(BlockId(11));
    f.charge()?;
    Ok(None)
}

/// Block 12, from node 36.
fn b12(f: &mut F<'_>) -> Step {
    // node 37: get "p.entity"
    f.charge()?;
    f.host_get(0, Reg(36)).map_err(|e| rt::at_node(37, e))?;
    // node 25: get "p.vec4"
    f.charge()?;
    f.host_get(4, Reg(23)).map_err(|e| rt::at_node(25, e))?;
    // node 24: Break Vec4
    f.charge()?;
    let r19: f64 = f64::from(f.vec4(Reg(23)).x);
    f.set(Reg(19), Value::Float(r19));
    let r20: f64 = f64::from(f.vec4(Reg(23)).y);
    f.set(Reg(20), Value::Float(r20));
    let r21: f64 = f64::from(f.vec4(Reg(23)).z);
    f.set(Reg(21), Value::Float(r21));
    let r22: f64 = f64::from(f.vec4(Reg(23)).w);
    f.set(Reg(22), Value::Float(r22));
    // node 41: get "p.quat"
    f.charge()?;
    f.host_get(8, Reg(43)).map_err(|e| rt::at_node(41, e))?;
    // node 40: Break Quat
    f.charge()?;
    let r39: f64 = f64::from(f.quat(Reg(43)).x);
    f.set(Reg(39), Value::Float(r39));
    let r40: f64 = f64::from(f.quat(Reg(43)).y);
    f.set(Reg(40), Value::Float(r40));
    let r41: f64 = f64::from(f.quat(Reg(43)).z);
    f.set(Reg(41), Value::Float(r41));
    let r42: f64 = f64::from(f.quat(Reg(43)).w);
    f.set(Reg(42), Value::Float(r42));
    // node 39: FloatMul
    f.charge()?;
    let r38: f64 = rt::float_mul(r21, r42);
    f.set(Reg(38), Value::Float(r38));
    // node 42: time
    f.charge()?;
    let r44: f64 = f.game_seconds();
    f.set(Reg(44), Value::Float(r44));
    let r45: i64 = f.tick();
    f.set(Reg(45), Value::Int(r45));
    // node 38: Ge
    f.charge()?;
    let r37: bool = r38 >= r44;
    f.set(Reg(37), Value::Bool(r37));
    // node 36: call "probe::tag", directly
    f.charge()?;
    let a0 = f.entity(Reg(36));
    let a1 = r37;
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(36, rt::arg_failed("probe::tag", "e", e)))?;
    let r35: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(35), Value::Entity(r35));
    f.end_block(BlockId(12));
    f.charge()?;
    Ok(None)
}
