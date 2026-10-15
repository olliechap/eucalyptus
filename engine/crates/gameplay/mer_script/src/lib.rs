//! Hot-reload generation that keeps an ECS snapshot, plus a visual-script runtime.
//! Swapping a real dynamic library is still to do. The snapshot string is preserved.

#![forbid(unsafe_code)]

#[derive(Clone, Debug, Default)]
pub struct ScriptHost {
    generation: u64,
    preserved: Option<String>,
}

impl ScriptHost {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn capture(&mut self, entities_ron: &str) {
        self.preserved = Some(entities_ron.to_string());
    }

    pub fn reload(&mut self) -> u64 {
        self.generation = self.generation.saturating_add(1);
        self.generation
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn preserved(&self) -> Option<&str> {
        self.preserved.as_deref()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ScriptNode {
    Gate { name: String, open: bool },
    SetNumber { name: String, value: f32 },
}

#[derive(Clone, Debug, Default)]
pub struct VisualScript {
    pub nodes: Vec<ScriptNode>,
}

impl VisualScript {
    pub fn eval(&self) -> Vec<(String, f32)> {
        let mut open = true;
        let mut out = Vec::new();
        for node in &self.nodes {
            match node {
                ScriptNode::Gate { open: gate, .. } => open = *gate,
                ScriptNode::SetNumber { name, value } if open => out.push((name.clone(), *value)),
                ScriptNode::SetNumber { .. } => {}
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mer_ecs::{World, WorldDesc};

    #[test]
    fn reload_keeps_the_snapshot_and_gates_block_numbers() {
        let world = World::new(WorldDesc::default());
        let snap = world.snapshot_entities().unwrap();
        let mut host = ScriptHost::new();
        host.capture(&snap);
        assert_eq!(host.reload(), 1);
        assert_eq!(host.preserved(), Some(snap.as_str()));
        let script = VisualScript {
            nodes: vec![
                ScriptNode::Gate {
                    name: "gate".into(),
                    open: false,
                },
                ScriptNode::SetNumber {
                    name: "speed".into(),
                    value: 2.0,
                },
                ScriptNode::Gate {
                    name: "later".into(),
                    open: true,
                },
                ScriptNode::SetNumber {
                    name: "speed".into(),
                    value: 4.0,
                },
            ],
        };
        assert_eq!(script.eval(), vec![("speed".into(), 4.0)]);
    }
}
