//! Graph `fx_variables` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xd7074fdfb076b9ef`, back end version 2.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `fx_variables`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("fx_variables", FINGERPRINT, 2, layout, run::<false>, run::<true>);

/// The fingerprint of the program this code was emitted from.
pub const FINGERPRINT: u64 = 0xd7074fdfb076b9ef;

type F<'r> = Frame<'r, crate::probe::Probe>;

/// The state layout and names the host runs this code with, without its program.
fn layout() -> GraphLayout {
    GraphLayout::new(0x00000000000000000000000000000000, 1, 0)
        .registers(&[
            Value::Float(0.0),
            Value::Int(0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::Int(0),
            Value::Int(0),
            Value::Int(0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec2(Vec2::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec3(Vec3::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Vec4(Vec4::ZERO),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Quat(Quat::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Transform(Transform::IDENTITY),
            Value::Entity(None),
            Value::Entity(None),
            Value::Entity(None),
            Value::Float(0.0),
            Value::Float(0.0),
        ])
        .variable("v0", PinType::Bool, Value::Bool(false))
        .variable("v1", PinType::Int, Value::Int(0))
        .variable("v2", PinType::Float, Value::Float(0.0))
        .variable("v3", PinType::Vec2, Value::Vec2(Vec2::ZERO))
        .variable("v4", PinType::Vec3, Value::Vec3(Vec3::ZERO))
        .variable("v5", PinType::Vec4, Value::Vec4(Vec4::ZERO))
        .variable("v6", PinType::Quat, Value::Quat(Quat::IDENTITY))
        .variable("v7", PinType::Transform, Value::Transform(Transform::IDENTITY))
        .variable("v8", PinType::Entity, Value::Entity(None))
        .variable("widened", PinType::Float, Value::Float(0.5))
        .host_items(&["p.bool", "p.int", "p.float", "p.vec2", "p.vec3", "p.vec4", "p.quat", "p.transform", "p.entity"])
        .entry(1, EntryEvent::Tick, Some(BlockId(0)), &[Reg(0), Reg(1)])
        .block(3)
        .block(4)
        .block(7)
        .block(8)
        .block(11)
        .block(12)
        .block(15)
        .block(16)
        .block(19)
        .block(20)
        .block(23)
        .block(24)
        .block(27)
        .block(28)
        .block(31)
        .block(32)
        .block(35)
        .block(36)
        .block(38)
        .capability(HostCapability::ReadProperty("p.bool".to_string()))
        .capability(HostCapability::ReadProperty("p.entity".to_string()))
        .capability(HostCapability::ReadProperty("p.float".to_string()))
        .capability(HostCapability::ReadProperty("p.int".to_string()))
        .capability(HostCapability::ReadProperty("p.quat".to_string()))
        .capability(HostCapability::ReadProperty("p.transform".to_string()))
        .capability(HostCapability::ReadProperty("p.vec2".to_string()))
        .capability(HostCapability::ReadProperty("p.vec3".to_string()))
        .capability(HostCapability::ReadProperty("p.vec4".to_string()))
        .capability(HostCapability::WriteProperty("p.bool".to_string()))
        .capability(HostCapability::WriteProperty("p.entity".to_string()))
        .capability(HostCapability::WriteProperty("p.float".to_string()))
        .capability(HostCapability::WriteProperty("p.int".to_string()))
        .capability(HostCapability::WriteProperty("p.quat".to_string()))
        .capability(HostCapability::WriteProperty("p.transform".to_string()))
        .capability(HostCapability::WriteProperty("p.vec2".to_string()))
        .capability(HostCapability::WriteProperty("p.vec3".to_string()))
        .capability(HostCapability::WriteProperty("p.vec4".to_string()))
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
        12 => b12::<ALL>(f),
        13 => b13::<ALL>(f),
        14 => b14::<ALL>(f),
        15 => b15::<ALL>(f),
        16 => b16::<ALL>(f),
        17 => b17::<ALL>(f),
        18 => b18::<ALL>(f),
        _ => Err(rt::missing_block(block)),
    }
}

/// Block 0, from node 3.
fn b0<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 2: variable "v0"
    f.charge()?;
    f.load_var(0, Reg(2)).map_err(|e| rt::at_node(2, e))?;
    // node 3: set "p.bool"
    f.charge()?;
    f.host_set(0, f.get(Reg(2))).map_err(|e| rt::at_node(3, e))?;
    f.end_block(BlockId(0));
    f.charge()?;
    Ok(Some(BlockId(1)))
}

/// Block 1, from node 4.
fn b1<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 5: get "p.bool"
    f.charge()?;
    f.host_get(0, Reg(4)).map_err(|e| rt::at_node(5, e))?;
    // node 4: set variable "v0"
    f.charge()?;
    f.store_var(0, f.get(Reg(4))).map_err(|e| rt::at_node(4, e))?;
    // node 4: Copy
    f.charge()?;
    f.set(Reg(3), f.get(Reg(4)));
    f.end_block(BlockId(1));
    f.charge()?;
    Ok(Some(BlockId(2)))
}

/// Block 2, from node 7.
fn b2<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 6: variable "v1"
    f.charge()?;
    f.load_var(1, Reg(5)).map_err(|e| rt::at_node(6, e))?;
    // node 7: set "p.int"
    f.charge()?;
    f.host_set(1, f.get(Reg(5))).map_err(|e| rt::at_node(7, e))?;
    f.end_block(BlockId(2));
    f.charge()?;
    Ok(Some(BlockId(3)))
}

/// Block 3, from node 8.
fn b3<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 9: get "p.int"
    f.charge()?;
    f.host_get(1, Reg(7)).map_err(|e| rt::at_node(9, e))?;
    // node 8: set variable "v1"
    f.charge()?;
    f.store_var(1, f.get(Reg(7))).map_err(|e| rt::at_node(8, e))?;
    // node 8: Copy
    f.charge()?;
    f.set(Reg(6), f.get(Reg(7)));
    f.end_block(BlockId(3));
    f.charge()?;
    Ok(Some(BlockId(4)))
}

/// Block 4, from node 11.
fn b4<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 10: variable "v2"
    f.charge()?;
    f.load_var(2, Reg(8)).map_err(|e| rt::at_node(10, e))?;
    // node 11: set "p.float"
    f.charge()?;
    f.host_set(2, f.get(Reg(8))).map_err(|e| rt::at_node(11, e))?;
    f.end_block(BlockId(4));
    f.charge()?;
    Ok(Some(BlockId(5)))
}

/// Block 5, from node 12.
fn b5<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 13: get "p.float"
    f.charge()?;
    f.host_get(2, Reg(10)).map_err(|e| rt::at_node(13, e))?;
    // node 12: set variable "v2"
    f.charge()?;
    f.store_var(2, f.get(Reg(10))).map_err(|e| rt::at_node(12, e))?;
    // node 12: Copy
    f.charge()?;
    f.set(Reg(9), f.get(Reg(10)));
    f.end_block(BlockId(5));
    f.charge()?;
    Ok(Some(BlockId(6)))
}

/// Block 6, from node 15.
fn b6<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 14: variable "v3"
    f.charge()?;
    f.load_var(3, Reg(11)).map_err(|e| rt::at_node(14, e))?;
    // node 15: set "p.vec2"
    f.charge()?;
    f.host_set(3, f.get(Reg(11))).map_err(|e| rt::at_node(15, e))?;
    f.end_block(BlockId(6));
    f.charge()?;
    Ok(Some(BlockId(7)))
}

/// Block 7, from node 16.
fn b7<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 17: get "p.vec2"
    f.charge()?;
    f.host_get(3, Reg(13)).map_err(|e| rt::at_node(17, e))?;
    // node 16: set variable "v3"
    f.charge()?;
    f.store_var(3, f.get(Reg(13))).map_err(|e| rt::at_node(16, e))?;
    // node 16: Copy
    f.charge()?;
    f.set(Reg(12), f.get(Reg(13)));
    f.end_block(BlockId(7));
    f.charge()?;
    Ok(Some(BlockId(8)))
}

/// Block 8, from node 19.
fn b8<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 18: variable "v4"
    f.charge()?;
    f.load_var(4, Reg(14)).map_err(|e| rt::at_node(18, e))?;
    // node 19: set "p.vec3"
    f.charge()?;
    f.host_set(4, f.get(Reg(14))).map_err(|e| rt::at_node(19, e))?;
    f.end_block(BlockId(8));
    f.charge()?;
    Ok(Some(BlockId(9)))
}

/// Block 9, from node 20.
fn b9<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 21: get "p.vec3"
    f.charge()?;
    f.host_get(4, Reg(16)).map_err(|e| rt::at_node(21, e))?;
    // node 20: set variable "v4"
    f.charge()?;
    f.store_var(4, f.get(Reg(16))).map_err(|e| rt::at_node(20, e))?;
    // node 20: Copy
    f.charge()?;
    f.set(Reg(15), f.get(Reg(16)));
    f.end_block(BlockId(9));
    f.charge()?;
    Ok(Some(BlockId(10)))
}

/// Block 10, from node 23.
fn b10<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 22: variable "v5"
    f.charge()?;
    f.load_var(5, Reg(17)).map_err(|e| rt::at_node(22, e))?;
    // node 23: set "p.vec4"
    f.charge()?;
    f.host_set(5, f.get(Reg(17))).map_err(|e| rt::at_node(23, e))?;
    f.end_block(BlockId(10));
    f.charge()?;
    Ok(Some(BlockId(11)))
}

/// Block 11, from node 24.
fn b11<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 25: get "p.vec4"
    f.charge()?;
    f.host_get(5, Reg(19)).map_err(|e| rt::at_node(25, e))?;
    // node 24: set variable "v5"
    f.charge()?;
    f.store_var(5, f.get(Reg(19))).map_err(|e| rt::at_node(24, e))?;
    // node 24: Copy
    f.charge()?;
    f.set(Reg(18), f.get(Reg(19)));
    f.end_block(BlockId(11));
    f.charge()?;
    Ok(Some(BlockId(12)))
}

/// Block 12, from node 27.
fn b12<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 26: variable "v6"
    f.charge()?;
    f.load_var(6, Reg(20)).map_err(|e| rt::at_node(26, e))?;
    // node 27: set "p.quat"
    f.charge()?;
    f.host_set(6, f.get(Reg(20))).map_err(|e| rt::at_node(27, e))?;
    f.end_block(BlockId(12));
    f.charge()?;
    Ok(Some(BlockId(13)))
}

/// Block 13, from node 28.
fn b13<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 29: get "p.quat"
    f.charge()?;
    f.host_get(6, Reg(22)).map_err(|e| rt::at_node(29, e))?;
    // node 28: set variable "v6"
    f.charge()?;
    f.store_var(6, f.get(Reg(22))).map_err(|e| rt::at_node(28, e))?;
    // node 28: Copy
    f.charge()?;
    f.set(Reg(21), f.get(Reg(22)));
    f.end_block(BlockId(13));
    f.charge()?;
    Ok(Some(BlockId(14)))
}

/// Block 14, from node 31.
fn b14<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 30: variable "v7"
    f.charge()?;
    f.load_var(7, Reg(23)).map_err(|e| rt::at_node(30, e))?;
    // node 31: set "p.transform"
    f.charge()?;
    f.host_set(7, f.get(Reg(23))).map_err(|e| rt::at_node(31, e))?;
    f.end_block(BlockId(14));
    f.charge()?;
    Ok(Some(BlockId(15)))
}

/// Block 15, from node 32.
fn b15<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 33: get "p.transform"
    f.charge()?;
    f.host_get(7, Reg(25)).map_err(|e| rt::at_node(33, e))?;
    // node 32: set variable "v7"
    f.charge()?;
    f.store_var(7, f.get(Reg(25))).map_err(|e| rt::at_node(32, e))?;
    // node 32: Copy
    f.charge()?;
    f.set(Reg(24), f.get(Reg(25)));
    f.end_block(BlockId(15));
    f.charge()?;
    Ok(Some(BlockId(16)))
}

/// Block 16, from node 35.
fn b16<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 34: variable "v8"
    f.charge()?;
    f.load_var(8, Reg(26)).map_err(|e| rt::at_node(34, e))?;
    // node 35: set "p.entity"
    f.charge()?;
    f.host_set(8, f.get(Reg(26))).map_err(|e| rt::at_node(35, e))?;
    f.end_block(BlockId(16));
    f.charge()?;
    Ok(Some(BlockId(17)))
}

/// Block 17, from node 36.
fn b17<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 37: get "p.entity"
    f.charge()?;
    f.host_get(8, Reg(28)).map_err(|e| rt::at_node(37, e))?;
    // node 36: set variable "v8"
    f.charge()?;
    f.store_var(8, f.get(Reg(28))).map_err(|e| rt::at_node(36, e))?;
    // node 36: Copy
    f.charge()?;
    f.set(Reg(27), f.get(Reg(28)));
    f.end_block(BlockId(17));
    f.charge()?;
    Ok(Some(BlockId(18)))
}

/// Block 18, from node 38.
fn b18<const ALL: bool>(f: &mut F<'_>) -> Step {
    // node 38: Int to Float
    f.charge()?;
    let r30: f64 = f.float(Reg(1));
    if ALL {
        f.set(Reg(30), Value::Float(r30));
    }
    // node 38: set variable "widened"
    f.charge()?;
    f.store_var(9, Value::Float(r30)).map_err(|e| rt::at_node(38, e))?;
    // node 38: Copy
    f.charge()?;
    let r29: f64 = r30;
    if ALL {
        f.set(Reg(29), Value::Float(r29));
    }
    f.end_block(BlockId(18));
    f.charge()?;
    Ok(None)
}
