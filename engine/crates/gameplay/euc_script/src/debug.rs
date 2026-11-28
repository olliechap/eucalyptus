//! The graph debugger: breakpoints on nodes, stepping on the fixed tick, and pin values, over
//! a serde protocol ([`DebugRequest`], [`DebugResponse`]) that the studio's graph view and
//! agents share.
//!
//! A breakpoint sits on a node with an exec input. When one of that node's blocks finishes its
//! ops, the module records the node's pin values and the graph's variables. The tick still runs
//! to its end, so debugging never changes what a graph computes, and the host pauses at the
//! tick boundary: [`ScriptHost::tick`] then runs nothing and reports `paused`, and the caller
//! holds its tick number until the debugger steps or continues. Step runs one tick and pauses
//! again; continue runs until the next breakpoint.

use serde::{Deserialize, Serialize};

use crate::graph::{NodeId, Value};
use crate::host::ScriptModuleId;
use crate::interp::RawHit;
use crate::{ScriptError, ScriptHost};

/// A value on the protocol. Entities are their bits; vectors and quaternions are their
/// components in order (a quaternion `[x, y, z, w]`), as graph literals write them.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DebugValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    Vec3([f32; 3]),
    Entity(Option<u64>),
    Vec2([f32; 2]),
    Vec4([f32; 4]),
    Quat([f32; 4]),
    Transform {
        translation: [f32; 3],
        rotation: [f32; 4],
        scale: [f32; 3],
    },
}

impl From<Value> for DebugValue {
    fn from(value: Value) -> Self {
        match value {
            Value::Bool(v) => Self::Bool(v),
            Value::Int(v) => Self::Int(v),
            Value::Float(v) => Self::Float(v),
            Value::Vec3(v) => Self::Vec3([v.x, v.y, v.z]),
            Value::Entity(v) => Self::Entity(v.map(|e| e.to_bits())),
            Value::Vec2(v) => Self::Vec2([v.x, v.y]),
            Value::Vec4(v) => Self::Vec4(v.to_array()),
            Value::Quat(q) => Self::Quat([q.x, q.y, q.z, q.w]),
            Value::Transform(t) => Self::Transform {
                translation: [t.translation.x, t.translation.y, t.translation.z],
                rotation: [t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w],
                scale: [t.scale.x, t.scale.y, t.scale.z],
            },
        }
    }
}

/// One data pin's value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PinValue {
    pub pin: String,
    pub output: bool,
    pub value: DebugValue,
}

/// One graph variable's value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VariableValue {
    pub name: String,
    pub value: DebugValue,
}

/// Where the host paused: the node, its pin values as the node ran and the graph's variables
/// at that moment.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BreakpointHit {
    pub module: u64,
    pub node: NodeId,
    pub tick: u64,
    pub pins: Vec<PinValue>,
    pub variables: Vec<VariableValue>,
}

/// A debugger request. Modules are [`ScriptModuleId`] numbers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "request", rename_all = "snake_case")]
pub enum DebugRequest {
    SetBreakpoint {
        module: u64,
        node: NodeId,
    },
    ClearBreakpoint {
        module: u64,
        node: NodeId,
    },
    Breakpoints {
        module: u64,
    },
    /// Pause before the next tick.
    Pause,
    /// Run one tick, then pause.
    Step,
    /// Run until the next breakpoint.
    Continue,
    State,
    Variables {
        module: u64,
    },
    /// A node's pin values now, between ticks.
    Pins {
        module: u64,
        node: NodeId,
    },
}

/// The answer to a [`DebugRequest`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "response", rename_all = "snake_case")]
pub enum DebugResponse {
    Ok,
    Breakpoints {
        module: u64,
        nodes: Vec<NodeId>,
    },
    State {
        paused: bool,
        /// A step is waiting for the next tick.
        stepping: bool,
        /// The breakpoint the host paused on, if a breakpoint paused it.
        hit: Option<BreakpointHit>,
    },
    Variables {
        module: u64,
        variables: Vec<VariableValue>,
    },
    Pins {
        module: u64,
        node: NodeId,
        pins: Vec<PinValue>,
    },
    Error {
        message: String,
    },
}

/// The host's debugger state.
#[derive(Debug, Default)]
pub(crate) struct Debugger {
    pub paused: bool,
    /// Run the next tick although paused, then pause again.
    pub step: bool,
    pub hit: Option<BreakpointHit>,
}

fn pins(program: &crate::GraphProgram, node: NodeId, registers: &[Value]) -> Vec<PinValue> {
    program
        .pins_of(node)
        .iter()
        .filter_map(|p| {
            Some(PinValue {
                pin: p.pin.clone(),
                output: p.output,
                value: (*registers.get(p.reg.0 as usize)?).into(),
            })
        })
        .collect()
}

fn variables(program: &crate::GraphProgram, values: &[Value]) -> Vec<VariableValue> {
    program
        .state_layout
        .variables
        .iter()
        .zip(values)
        .map(|(var, value)| VariableValue {
            name: var.name.clone(),
            value: (*value).into(),
        })
        .collect()
}

impl ScriptHost {
    pub(crate) fn hit_of(&self, index: usize, raw: RawHit, tick: u64) -> BreakpointHit {
        let module = &self.graphs[index];
        BreakpointHit {
            module: module.info.id.0,
            node: raw.node,
            tick,
            pins: pins(&module.program, raw.node, &raw.registers),
            variables: variables(&module.program, &raw.variables),
        }
    }

    /// Breaks when `node` runs in module `id`. The node needs an exec input.
    pub fn set_breakpoint(&mut self, id: ScriptModuleId, node: NodeId) -> Result<(), ScriptError> {
        let module = self.graph_mut(id)?;
        if !module.program.blocks.iter().any(|b| b.node == node) {
            return Err(ScriptError::NoBreakTarget(node));
        }
        module.breakpoints.insert(node);
        module.mark_breaks();
        Ok(())
    }

    /// Removes a breakpoint. Removing one that is not set does nothing.
    pub fn clear_breakpoint(
        &mut self,
        id: ScriptModuleId,
        node: NodeId,
    ) -> Result<(), ScriptError> {
        let module = self.graph_mut(id)?;
        module.breakpoints.remove(&node);
        module.mark_breaks();
        Ok(())
    }

    /// The nodes with a breakpoint in module `id`, in id order.
    pub fn breakpoints(&self, id: ScriptModuleId) -> Vec<NodeId> {
        self.graph(id)
            .map(|m| m.breakpoints.iter().copied().collect())
            .unwrap_or_default()
    }

    /// Pauses before the next tick.
    pub fn debug_pause(&mut self) {
        self.debugger.paused = true;
    }

    /// Runs the next tick, then pauses.
    pub fn debug_step(&mut self) {
        self.debugger.step = true;
    }

    /// Runs until the next breakpoint.
    pub fn debug_continue(&mut self) {
        self.debugger.paused = false;
        self.debugger.step = false;
        self.debugger.hit = None;
    }

    /// Whether the debugger holds the host.
    pub fn debug_paused(&self) -> bool {
        self.debugger.paused
    }

    /// The breakpoint the host paused on.
    pub fn breakpoint_hit(&self) -> Option<&BreakpointHit> {
        self.debugger.hit.as_ref()
    }

    /// A node's pin values from module `id`'s registers now. Between ticks they hold what each
    /// pin carried the last time its node ran.
    pub fn pin_values(
        &self,
        id: ScriptModuleId,
        node: NodeId,
    ) -> Result<Vec<PinValue>, ScriptError> {
        let module = self.graph(id)?;
        Ok(pins(&module.program, node, &module.state.registers))
    }

    /// Answers one debugger request.
    pub fn debug(&mut self, request: &DebugRequest) -> DebugResponse {
        let answer = |result: Result<DebugResponse, ScriptError>| {
            result.unwrap_or_else(|err| DebugResponse::Error {
                message: err.to_string(),
            })
        };
        match request {
            DebugRequest::SetBreakpoint { module, node } => answer(
                self.set_breakpoint(ScriptModuleId(*module), *node)
                    .map(|()| DebugResponse::Ok),
            ),
            DebugRequest::ClearBreakpoint { module, node } => answer(
                self.clear_breakpoint(ScriptModuleId(*module), *node)
                    .map(|()| DebugResponse::Ok),
            ),
            DebugRequest::Breakpoints { module } => answer(
                self.graph(ScriptModuleId(*module))
                    .map(|_| DebugResponse::Breakpoints {
                        module: *module,
                        nodes: self.breakpoints(ScriptModuleId(*module)),
                    }),
            ),
            DebugRequest::Pause => {
                self.debug_pause();
                DebugResponse::Ok
            }
            DebugRequest::Step => {
                self.debug_step();
                DebugResponse::Ok
            }
            DebugRequest::Continue => {
                self.debug_continue();
                DebugResponse::Ok
            }
            DebugRequest::State => DebugResponse::State {
                paused: self.debugger.paused,
                stepping: self.debugger.step,
                hit: self.debugger.hit.clone(),
            },
            DebugRequest::Variables { module } => answer(self.graph(ScriptModuleId(*module)).map(
                |m| DebugResponse::Variables {
                    module: *module,
                    variables: variables(&m.program, &m.state.variables),
                },
            )),
            DebugRequest::Pins { module, node } => {
                answer(self.pin_values(ScriptModuleId(*module), *node).map(|pins| {
                    DebugResponse::Pins {
                        module: *module,
                        node: *node,
                        pins,
                    }
                }))
            }
        }
    }
}
