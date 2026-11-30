//! Graph `fx_variables` compiled to Rust by euc_script's graph back end.
//!
//! Generated (SCRIPT-06): do not edit. Change the graph and generate the code again.
//! Source asset `00000000000000000000000000000000`, program fingerprint `0xd7074fdfb076b9ef`, back end version 4.
//! Each op names the graph node it came from.

#![forbid(unsafe_code)]
#![allow(clippy::all, clippy::pedantic, clippy::nursery, clippy::restriction)]

use euc_script::compiled::prelude::*;

/// `fx_variables`, compiled: add it to the host's bindings with `HostBindings::add_compiled`.
pub const GRAPH: CompiledGraph<crate::probe::Probe> = CompiledGraph::new("fx_variables", FINGERPRINT, 4, layout, run::<false>, run::<true>);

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

/// Runs from a block to the end of its path; `ALL` writes every result back, as the interpreter does.
fn run<const ALL: bool>(f: &mut F<'_>, block: BlockId) -> Step {
    match block.0 {
        0 => {
            if !ALL { f.charge_n(2)?; }
            // Block 0, from node 3.
            // node 2: variable "v0"
            if ALL { f.charge()?; }
            let r2: bool = f.var_as(0, rt::bool_of).map_err(|e| rt::at_node(2, e))?;
            if ALL {
                f.set(Reg(2), Value::Bool(r2));
            }
            // node 3: set "p.bool"
            if ALL { f.charge()?; }
            f.host_set(0, Value::Bool(r2)).map_err(|e| rt::at_node(3, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(0))])?; }
            f.end_block(BlockId(0));
            if ALL { f.charge()?; }
            // Block 1, from node 4.
            // node 5: get "p.bool"
            if ALL { f.charge()?; }
            let r4: bool = rt::bool_of(&f.host_value(0, PinType::Bool).map_err(|e| rt::at_node(5, e))?);
            if ALL {
                f.set(Reg(4), Value::Bool(r4));
            }
            // node 4: set variable "v0"
            f.charge()?;
            f.store_var(0, Value::Bool(r4)).map_err(|e| rt::at_node(4, e))?;
            if !ALL { f.charge_over(4, &[(1, BlockId(1))])?; }
            // node 4: Copy
            if ALL { f.charge()?; }
            let r3: bool = r4;
            if ALL {
                f.set(Reg(3), Value::Bool(r3));
            }
            f.end_block(BlockId(1));
            if ALL { f.charge()?; }
            // Block 2, from node 7.
            // node 6: variable "v1"
            if ALL { f.charge()?; }
            let r5: i64 = f.var_as(1, rt::int_of).map_err(|e| rt::at_node(6, e))?;
            if ALL {
                f.set(Reg(5), Value::Int(r5));
            }
            // node 7: set "p.int"
            if ALL { f.charge()?; }
            f.host_set(1, Value::Int(r5)).map_err(|e| rt::at_node(7, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(2))])?; }
            f.end_block(BlockId(2));
            if ALL { f.charge()?; }
            // Block 3, from node 8.
            // node 9: get "p.int"
            if ALL { f.charge()?; }
            let r7: i64 = rt::int_of(&f.host_value(1, PinType::Int).map_err(|e| rt::at_node(9, e))?);
            if ALL {
                f.set(Reg(7), Value::Int(r7));
            }
            // node 8: set variable "v1"
            f.charge()?;
            f.store_var(1, Value::Int(r7)).map_err(|e| rt::at_node(8, e))?;
            if !ALL { f.charge_over(4, &[(1, BlockId(3))])?; }
            // node 8: Copy
            if ALL { f.charge()?; }
            let r6: i64 = r7;
            if ALL {
                f.set(Reg(6), Value::Int(r6));
            }
            f.end_block(BlockId(3));
            if ALL { f.charge()?; }
            // Block 4, from node 11.
            // node 10: variable "v2"
            if ALL { f.charge()?; }
            let r8: f64 = f.var_as(2, rt::float_of).map_err(|e| rt::at_node(10, e))?;
            if ALL {
                f.set(Reg(8), Value::Float(r8));
            }
            // node 11: set "p.float"
            if ALL { f.charge()?; }
            f.host_set(2, Value::Float(r8)).map_err(|e| rt::at_node(11, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(4))])?; }
            f.end_block(BlockId(4));
            if ALL { f.charge()?; }
            // Block 5, from node 12.
            // node 13: get "p.float"
            if ALL { f.charge()?; }
            let r10: f64 = rt::float_of(&f.host_value(2, PinType::Float).map_err(|e| rt::at_node(13, e))?);
            if ALL {
                f.set(Reg(10), Value::Float(r10));
            }
            // node 12: set variable "v2"
            f.charge()?;
            f.store_var(2, Value::Float(r10)).map_err(|e| rt::at_node(12, e))?;
            if !ALL { f.charge_over(4, &[(1, BlockId(5))])?; }
            // node 12: Copy
            if ALL { f.charge()?; }
            let r9: f64 = r10;
            if ALL {
                f.set(Reg(9), Value::Float(r9));
            }
            f.end_block(BlockId(5));
            if ALL { f.charge()?; }
            // Block 6, from node 15.
            // node 14: variable "v3"
            if ALL { f.charge()?; }
            let r11: Vec2 = f.var_as(3, rt::vec2_of).map_err(|e| rt::at_node(14, e))?;
            if ALL {
                f.set(Reg(11), Value::Vec2(r11));
            }
            // node 15: set "p.vec2"
            if ALL { f.charge()?; }
            f.host_set(3, Value::Vec2(r11)).map_err(|e| rt::at_node(15, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(6))])?; }
            f.end_block(BlockId(6));
            if ALL { f.charge()?; }
            // Block 7, from node 16.
            // node 17: get "p.vec2"
            if ALL { f.charge()?; }
            let r13: Vec2 = rt::vec2_of(&f.host_value(3, PinType::Vec2).map_err(|e| rt::at_node(17, e))?);
            if ALL {
                f.set(Reg(13), Value::Vec2(r13));
            }
            // node 16: set variable "v3"
            f.charge()?;
            f.store_var(3, Value::Vec2(r13)).map_err(|e| rt::at_node(16, e))?;
            if !ALL { f.charge_over(4, &[(1, BlockId(7))])?; }
            // node 16: Copy
            if ALL { f.charge()?; }
            let r12: Vec2 = r13;
            if ALL {
                f.set(Reg(12), Value::Vec2(r12));
            }
            f.end_block(BlockId(7));
            if ALL { f.charge()?; }
            // Block 8, from node 19.
            // node 18: variable "v4"
            if ALL { f.charge()?; }
            let r14: Vec3 = f.var_as(4, rt::vec3_of).map_err(|e| rt::at_node(18, e))?;
            if ALL {
                f.set(Reg(14), Value::Vec3(r14));
            }
            // node 19: set "p.vec3"
            if ALL { f.charge()?; }
            f.host_set(4, Value::Vec3(r14)).map_err(|e| rt::at_node(19, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(8))])?; }
            f.end_block(BlockId(8));
            if ALL { f.charge()?; }
            // Block 9, from node 20.
            // node 21: get "p.vec3"
            if ALL { f.charge()?; }
            let r16: Vec3 = rt::vec3_of(&f.host_value(4, PinType::Vec3).map_err(|e| rt::at_node(21, e))?);
            if ALL {
                f.set(Reg(16), Value::Vec3(r16));
            }
            // node 20: set variable "v4"
            f.charge()?;
            f.store_var(4, Value::Vec3(r16)).map_err(|e| rt::at_node(20, e))?;
            if !ALL { f.charge_over(4, &[(1, BlockId(9))])?; }
            // node 20: Copy
            if ALL { f.charge()?; }
            let r15: Vec3 = r16;
            if ALL {
                f.set(Reg(15), Value::Vec3(r15));
            }
            f.end_block(BlockId(9));
            if ALL { f.charge()?; }
            // Block 10, from node 23.
            // node 22: variable "v5"
            if ALL { f.charge()?; }
            let r17: Vec4 = f.var_as(5, rt::vec4_of).map_err(|e| rt::at_node(22, e))?;
            if ALL {
                f.set(Reg(17), Value::Vec4(r17));
            }
            // node 23: set "p.vec4"
            if ALL { f.charge()?; }
            f.host_set(5, Value::Vec4(r17)).map_err(|e| rt::at_node(23, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(10))])?; }
            f.end_block(BlockId(10));
            if ALL { f.charge()?; }
            // Block 11, from node 24.
            // node 25: get "p.vec4"
            if ALL { f.charge()?; }
            let r19: Vec4 = rt::vec4_of(&f.host_value(5, PinType::Vec4).map_err(|e| rt::at_node(25, e))?);
            if ALL {
                f.set(Reg(19), Value::Vec4(r19));
            }
            // node 24: set variable "v5"
            f.charge()?;
            f.store_var(5, Value::Vec4(r19)).map_err(|e| rt::at_node(24, e))?;
            if !ALL { f.charge_over(4, &[(1, BlockId(11))])?; }
            // node 24: Copy
            if ALL { f.charge()?; }
            let r18: Vec4 = r19;
            if ALL {
                f.set(Reg(18), Value::Vec4(r18));
            }
            f.end_block(BlockId(11));
            if ALL { f.charge()?; }
            // Block 12, from node 27.
            // node 26: variable "v6"
            if ALL { f.charge()?; }
            let r20: Quat = f.var_as(6, rt::quat_of).map_err(|e| rt::at_node(26, e))?;
            if ALL {
                f.set(Reg(20), Value::Quat(r20));
            }
            // node 27: set "p.quat"
            if ALL { f.charge()?; }
            f.host_set(6, Value::Quat(r20)).map_err(|e| rt::at_node(27, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(12))])?; }
            f.end_block(BlockId(12));
            if ALL { f.charge()?; }
            // Block 13, from node 28.
            // node 29: get "p.quat"
            if ALL { f.charge()?; }
            let r22: Quat = rt::quat_of(&f.host_value(6, PinType::Quat).map_err(|e| rt::at_node(29, e))?);
            if ALL {
                f.set(Reg(22), Value::Quat(r22));
            }
            // node 28: set variable "v6"
            f.charge()?;
            f.store_var(6, Value::Quat(r22)).map_err(|e| rt::at_node(28, e))?;
            if !ALL { f.charge_over(4, &[(1, BlockId(13))])?; }
            // node 28: Copy
            if ALL { f.charge()?; }
            let r21: Quat = r22;
            if ALL {
                f.set(Reg(21), Value::Quat(r21));
            }
            f.end_block(BlockId(13));
            if ALL { f.charge()?; }
            // Block 14, from node 31.
            // node 30: variable "v7"
            if ALL { f.charge()?; }
            let r23: Transform = f.var_as(7, rt::transform_of).map_err(|e| rt::at_node(30, e))?;
            if ALL {
                f.set(Reg(23), Value::Transform(r23));
            }
            // node 31: set "p.transform"
            if ALL { f.charge()?; }
            f.host_set(7, Value::Transform(r23)).map_err(|e| rt::at_node(31, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(14))])?; }
            f.end_block(BlockId(14));
            if ALL { f.charge()?; }
            // Block 15, from node 32.
            // node 33: get "p.transform"
            if ALL { f.charge()?; }
            let r25: Transform = rt::transform_of(&f.host_value(7, PinType::Transform).map_err(|e| rt::at_node(33, e))?);
            if ALL {
                f.set(Reg(25), Value::Transform(r25));
            }
            // node 32: set variable "v7"
            f.charge()?;
            f.store_var(7, Value::Transform(r25)).map_err(|e| rt::at_node(32, e))?;
            if !ALL { f.charge_over(4, &[(1, BlockId(15))])?; }
            // node 32: Copy
            if ALL { f.charge()?; }
            let r24: Transform = r25;
            if ALL {
                f.set(Reg(24), Value::Transform(r24));
            }
            f.end_block(BlockId(15));
            if ALL { f.charge()?; }
            // Block 16, from node 35.
            // node 34: variable "v8"
            if ALL { f.charge()?; }
            let r26: Option<Entity> = f.var_as(8, rt::entity_of).map_err(|e| rt::at_node(34, e))?;
            if ALL {
                f.set(Reg(26), Value::Entity(r26));
            }
            // node 35: set "p.entity"
            if ALL { f.charge()?; }
            f.host_set(8, Value::Entity(r26)).map_err(|e| rt::at_node(35, e))?;
            if !ALL { f.charge_over(2, &[(0, BlockId(16))])?; }
            f.end_block(BlockId(16));
            if ALL { f.charge()?; }
            // Block 17, from node 36.
            // node 37: get "p.entity"
            if ALL { f.charge()?; }
            let r28: Option<Entity> = rt::entity_of(&f.host_value(8, PinType::Entity).map_err(|e| rt::at_node(37, e))?);
            if ALL {
                f.set(Reg(28), Value::Entity(r28));
            }
            // node 36: set variable "v8"
            f.charge()?;
            f.store_var(8, Value::Entity(r28)).map_err(|e| rt::at_node(36, e))?;
            if !ALL { f.charge_over(4, &[(1, BlockId(17))])?; }
            // node 36: Copy
            if ALL { f.charge()?; }
            let r27: Option<Entity> = r28;
            if ALL {
                f.set(Reg(27), Value::Entity(r27));
            }
            f.end_block(BlockId(17));
            if ALL { f.charge()?; }
            // Block 18, from node 38.
            // node 38: Int to Float
            if ALL { f.charge()?; }
            let f1_f = f.float(Reg(1));
            let r30: f64 = f1_f;
            if ALL {
                f.set(Reg(30), Value::Float(r30));
            }
            // node 38: set variable "widened"
            if ALL { f.charge()?; }
            f.store_var(9, Value::Float(r30)).map_err(|e| rt::at_node(38, e))?;
            if !ALL { f.charge_end(2, BlockId(18))?; }
            // node 38: Copy
            if ALL { f.charge()?; }
            let r29: f64 = r30;
            if ALL {
                f.set(Reg(29), Value::Float(r29));
            }
            f.end_block(BlockId(18));
            if ALL { f.charge()?; }
            return Ok(None)
        }
        _ => Err(rt::missing_block(block)),
    }
}
