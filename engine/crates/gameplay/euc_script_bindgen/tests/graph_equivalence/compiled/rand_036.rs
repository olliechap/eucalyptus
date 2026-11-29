//! Graph `rand_036` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0x280a344da9ec20ef`, back end version 1.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `rand_036`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("rand_036", FINGERPRINT, 1, run);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0x280a344da9ec20ef;

type F<'r> = Frame<'r, crate::probe::Probe>;

fn run(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => b0(f),
        1 => b1(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 6.
fn b0(f: &mut F<'_>) -> Step {
    // node 10: get "p.transform"
    f.charge()?;
    f.host_get(1, Reg(9)).map_err(|e| rt::at_node(10, e))?;
    // node 11: get "p.transform"
    f.charge()?;
    f.host_get(1, Reg(10)).map_err(|e| rt::at_node(11, e))?;
    // node 9: TransformMul
    f.charge()?;
    let r8: Transform = f.transform(Reg(9)).mul_transform(&f.transform(Reg(10)));
    f.set(Reg(8), Value::Transform(r8));
    // node 8: Break Transform
    f.charge()?;
    let r5: Vec3 = r8.translation;
    f.set(Reg(5), Value::Vec3(r5));
    let r6: Quat = r8.rotation;
    f.set(Reg(6), Value::Quat(r6));
    let r7: Vec3 = r8.scale;
    f.set(Reg(7), Value::Vec3(r7));
    // node 14: time
    f.charge()?;
    let r15: f64 = f.game_seconds();
    f.set(Reg(15), Value::Float(r15));
    let r16: i64 = f.tick();
    f.set(Reg(16), Value::Int(r16));
    // node 15: get "p.float"
    f.charge()?;
    f.host_get(2, Reg(17)).map_err(|e| rt::at_node(15, e))?;
    // node 16: time
    f.charge()?;
    let r18: f64 = f.game_seconds();
    f.set(Reg(18), Value::Float(r18));
    let r19: i64 = f.tick();
    f.set(Reg(19), Value::Int(r19));
    // node 13: FloatClamp
    f.charge()?;
    let r14: f64 = rt::float_clamp(r15, f.float(Reg(17)), r18);
    f.set(Reg(14), Value::Float(r14));
    // node 12: wind
    f.charge()?;
    let wind = f.wind(r5, r14 as f32);
    let r11: Vec3 = wind.0;
    f.set(Reg(11), Value::Vec3(r11));
    let r12: f64 = wind.1;
    f.set(Reg(12), Value::Float(r12));
    let r13: f64 = wind.2;
    f.set(Reg(13), Value::Float(r13));
    // node 7: Vec3Add
    f.charge()?;
    let r4: Vec3 = r5 + r11;
    f.set(Reg(4), Value::Vec3(r4));
    // node 6: set "p.vec3"
    f.charge()?;
    f.host_set(0, Value::Vec3(r4)).map_err(|e| rt::at_node(6, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 17.
fn b1(f: &mut F<'_>) -> Step {
    // node 18: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(21)).map_err(|e| rt::at_node(18, e))?;
    // node 19: get "p.bool"
    f.charge()?;
    f.host_get(4, Reg(22)).map_err(|e| rt::at_node(19, e))?;
    // node 17: call "probe::tag", directly
    f.charge()?;
    let a0 = f.entity(Reg(21));
    let a1 = f.boolean(Reg(22));
    let cx = f.direct_call();
    let a0 = rt::arg_entity(a0).map_err(|e| rt::at_node(17, rt::arg_failed("probe::tag", "e", e)))?;
    let r20: Option<Entity> = crate::probe::api::tag(rt::lend_mut(cx), a0, a1);
    f.set(Reg(20), Value::Entity(r20));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(None)
}
