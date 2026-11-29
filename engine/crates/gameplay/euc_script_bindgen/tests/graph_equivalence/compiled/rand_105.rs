//! Graph `rand_105` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x7002a1f69c56b311`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_105`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_105", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x7002a1f69c56b311;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        2 => b2(f),
        3 => b3(f),
        4 => b4(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 5.
fn b0(f: &mut F<'_>) -> Step {
    // node 6: get "p.transform"
    f.charge()?;
    f.host_get(0, Reg(3)).map_err(|e| rt::at_node(6, e))?;
    // node 5: set "p.transform"
    f.charge()?;
    f.host_set(0, f.get(Reg(3))).map_err(|e| rt::at_node(5, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(None)
}

/// Block 1, from node 7.
fn b1(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(f.sequence(&[Some(BlockId(2)), Some(BlockId(3))]))
}

/// Block 2, from node 8.
fn b2(f: &mut F<'_>) -> Step {
    // node 11: get "p.vec4"
    f.charge()?;
    f.host_get(2, Reg(9)).map_err(|e| rt::at_node(11, e))?;
    // node 10: Break Vec4
    f.charge()?;
    let r5: f64 = f64::from(f.vec4(Reg(9)).x);
    f.set(Reg(5), Value::Float(r5));
    let r6: f64 = f64::from(f.vec4(Reg(9)).y);
    f.set(Reg(6), Value::Float(r6));
    let r7: f64 = f64::from(f.vec4(Reg(9)).z);
    f.set(Reg(7), Value::Float(r7));
    let r8: f64 = f64::from(f.vec4(Reg(9)).w);
    f.set(Reg(8), Value::Float(r8));
    // node 14: get "p.vec3"
    f.charge()?;
    f.host_get(3, Reg(14)).map_err(|e| rt::at_node(14, e))?;
    // node 15: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(15)).map_err(|e| rt::at_node(15, e))?;
    // node 13: Vec3Add
    f.charge()?;
    let r13: Vec3 = f.vec3(Reg(14)) + f.vec3(Reg(15));
    f.set(Reg(13), Value::Vec3(r13));
    // node 16: Break Vec4
    f.charge()?;
    let r16: f64 = f64::from(f.vec4(Reg(9)).x);
    f.set(Reg(16), Value::Float(r16));
    let r17: f64 = f64::from(f.vec4(Reg(9)).y);
    f.set(Reg(17), Value::Float(r17));
    let r18: f64 = f64::from(f.vec4(Reg(9)).z);
    f.set(Reg(18), Value::Float(r18));
    let r19: f64 = f64::from(f.vec4(Reg(9)).w);
    f.set(Reg(19), Value::Float(r19));
    // node 12: wind
    f.charge()?;
    let wind = f.wind(r13, r16 as f32);
    let r10: Vec3 = wind.0;
    f.set(Reg(10), Value::Vec3(r10));
    let r11: f64 = wind.1;
    f.set(Reg(11), Value::Float(r11));
    let r12: f64 = wind.2;
    f.set(Reg(12), Value::Float(r12));
    // node 9: Make Vec2
    f.charge()?;
    let r4: Vec2 = Vec2::new(r8 as f32, r11 as f32);
    f.set(Reg(4), Value::Vec2(r4));
    // node 8: set "p.vec2"
    f.charge()?;
    f.host_set(1, Value::Vec2(r4)).map_err(|e| rt::at_node(8, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(None)
}

/// Block 3, from node 17.
fn b3(f: &mut F<'_>) -> Step {
    // node 18: get "p.entity"
    f.charge()?;
    f.host_get(5, Reg(20)).map_err(|e| rt::at_node(18, e))?;
    // node 20: Break Transform
    f.charge()?;
    let r22: Vec3 = Transform { translation: Vec3::new(0.0, 0.5, -1.0), rotation: Quat::IDENTITY, scale: Vec3::new(-1.0, 1.0, -1.0) }.translation;
    f.set(Reg(22), Value::Vec3(r22));
    let r23: Quat = Transform { translation: Vec3::new(0.0, 0.5, -1.0), rotation: Quat::IDENTITY, scale: Vec3::new(-1.0, 1.0, -1.0) }.rotation;
    f.set(Reg(23), Value::Quat(r23));
    let r24: Vec3 = Transform { translation: Vec3::new(0.0, 0.5, -1.0), rotation: Quat::IDENTITY, scale: Vec3::new(-1.0, 1.0, -1.0) }.scale;
    f.set(Reg(24), Value::Vec3(r24));
    // node 19: call "probe::turn", directly
    f.charge()?;
    let a0 = r23;
    let a1 = r22;
    f.direct_call();
    let r21: Vec3 = crate::probe::api::turn(a0, a1);
    f.set(Reg(21), Value::Vec3(r21));
    // node 17: call "fx.note"
    f.charge()?;
    f.host_call(4, &[f.get(Reg(20)), Value::Vec3(r21)], None).map_err(|e| rt::at_node(17, e))?;
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 21.
fn b4(f: &mut F<'_>) -> Step {
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(f.sequence(&[None, None]))
}
