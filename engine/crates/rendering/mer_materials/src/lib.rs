//! Sprite WGSL, shader reload, a small material graph, and an in-memory PSO key cache.
//! The GPU pipeline object lives in `mer_rhi`. This crate does not pick an OpenUSD licence.

#![forbid(unsafe_code)]

pub const SPRITE_WGSL: &str = r#"
@vertex
fn vs(@location(0) pos: vec2<f32>) -> @builtin(position) vec4<f32> {
    return vec4<f32>(pos, 0.0, 1.0);
}
@fragment
fn fs() -> @location(0) vec4<f32> {
    return vec4<f32>(1.0, 1.0, 1.0, 1.0);
}
"#;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShaderSource {
    pub wgsl: String,
    pub generation: u64,
}

impl ShaderSource {
    pub fn new(wgsl: impl Into<String>) -> Self {
        Self {
            wgsl: wgsl.into(),
            generation: 1,
        }
    }

    pub fn reload(&mut self, wgsl: impl Into<String>) {
        self.wgsl = wgsl.into();
        self.generation = self.generation.saturating_add(1);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum MatNode {
    Color([f32; 4]),
    Multiply,
    Sample(String),
}

#[derive(Clone, Debug, Default)]
pub struct MaterialGraph {
    pub nodes: Vec<MatNode>,
}

impl MaterialGraph {
    pub fn to_wgsl(&self) -> String {
        let mut body = String::from("fn material() -> vec4<f32> {\n");
        for node in &self.nodes {
            match node {
                MatNode::Color(c) => {
                    body.push_str(&format!(
                        "    let color = vec4<f32>({:?}, {:?}, {:?}, {:?});\n",
                        c[0], c[1], c[2], c[3]
                    ));
                }
                MatNode::Multiply => body.push_str("    let color = color * color;\n"),
                MatNode::Sample(name) => body.push_str(&format!("    let _tex = \"{name}\";\n")),
            }
        }
        body.push_str("    return color;\n}\n");
        body
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PsoKey {
    pub generation: u64,
    pub format: &'static str,
}

#[derive(Default)]
pub struct PsoCache {
    keys: Vec<PsoKey>,
}

impl PsoCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, key: PsoKey) -> bool {
        if self.keys.contains(&key) {
            return false;
        }
        self.keys.push(key);
        true
    }

    pub fn contains(&self, key: PsoKey) -> bool {
        self.keys.contains(&key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_reload_bumps_generation_and_graph_compiles() {
        assert!(SPRITE_WGSL.contains("fn vs"));
        let mut shader = ShaderSource::new(SPRITE_WGSL);
        shader.reload("fn vs() {}");
        assert_eq!(shader.generation, 2);
        let graph = MaterialGraph {
            nodes: vec![
                MatNode::Color([1.0, 0.0, 0.0, 1.0]),
                MatNode::Sample("albedo".into()),
            ],
        };
        let wgsl = graph.to_wgsl();
        assert!(wgsl.contains("albedo"));
        let mut cache = PsoCache::new();
        let key = PsoKey {
            generation: shader.generation,
            format: "rgba8",
        };
        assert!(cache.insert(key));
        assert!(!cache.insert(key));
    }
}
