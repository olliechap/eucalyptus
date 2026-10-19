//! The animation preview: the graph played on the test biped, read back as bone lines.
//!
//! There is no skinned test character yet, so the preview is the skeleton: one line from each
//! joint to its parent, in model space. The graph runs through `euc_animation`'s own
//! [`AnimGraphInstance`]; each clip it names plays a stand-in leg cycle (see
//! [`crate::animation::bind_preview`]). Parameters are set here for the preview only; they do
//! not change the graph.

use std::sync::Arc;

use euc_animation::{
    AnimGraph, AnimGraphInstance, AnimNotify, BoundGraph, ParamKind, ParamValue, Pose,
};
use euc_math::Transform;

use crate::animation::bind_preview;

/// One bone: from the parent joint to the joint, model space, metres, +Y up, +Z forward.
pub type Bone = ([f32; 3], [f32; 3]);

/// A graph playing on the test biped.
pub struct AnimPreview {
    graph: Arc<BoundGraph>,
    instance: AnimGraphInstance,
    pose: Pose,
    model: Vec<Transform>,
    notifies: Vec<AnimNotify>,
    /// Seconds played.
    pub time: f32,
}

impl AnimPreview {
    /// Binds `graph` to the test biped. An error is binding's message.
    pub fn new(graph: &AnimGraph) -> Result<Self, String> {
        let bound = bind_preview(graph)?;
        let joints = bound.skeleton.len();
        let mut preview = Self {
            instance: AnimGraphInstance::new(Arc::clone(&bound)),
            pose: Pose::rest(&bound.skeleton),
            model: vec![Transform::IDENTITY; joints],
            notifies: Vec::with_capacity(16),
            graph: bound,
            time: 0.0,
        };
        preview.step(0.0)?;
        Ok(preview)
    }

    /// The graph's parameters with their starting values.
    pub fn parameters(&self) -> Vec<(String, ParamKind)> {
        self.graph
            .source
            .parameters
            .iter()
            .map(|p| (p.name.clone(), p.kind))
            .collect()
    }

    /// A parameter's value now.
    pub fn value(&self, name: &str) -> Option<ParamValue> {
        self.instance.param(name)
    }

    pub fn set_float(&mut self, name: &str, value: f32) -> Result<(), String> {
        self.instance
            .set_float(name, value)
            .map_err(|e| e.to_string())
    }

    pub fn set_bool(&mut self, name: &str, value: bool) -> Result<(), String> {
        self.instance
            .set_bool(name, value)
            .map_err(|e| e.to_string())
    }

    pub fn set_int(&mut self, name: &str, value: u32) -> Result<(), String> {
        self.instance
            .set_int(name, value)
            .map_err(|e| e.to_string())
    }

    pub fn fire(&mut self, name: &str) -> Result<(), String> {
        self.instance.fire(name).map_err(|e| e.to_string())
    }

    /// Plays `dt` seconds.
    pub fn step(&mut self, dt: f32) -> Result<(), String> {
        self.notifies.clear();
        self.instance
            .evaluate(dt, &mut self.pose, &mut self.notifies)
            .map_err(|e| e.to_string())?;
        self.pose
            .model_transforms(&self.graph.skeleton, &mut self.model);
        self.time += dt.max(0.0);
        Ok(())
    }

    /// The bones of the current pose.
    pub fn bones(&self) -> Vec<Bone> {
        let skeleton = &self.graph.skeleton;
        (0..skeleton.len())
            .filter_map(|joint| {
                let parent = skeleton.parent(joint as u16)? as usize;
                let at = |i: usize| {
                    let t = self.model[i].translation;
                    [t.x, t.y, t.z]
                };
                Some((at(parent), at(joint)))
            })
            .collect()
    }

    /// Each machine and the state it is in.
    pub fn states(&self) -> Vec<(String, String)> {
        self.graph
            .source
            .machines
            .iter()
            .filter_map(|m| {
                let state = self.instance.state_name(&m.name)?;
                Some((m.name.clone(), state.to_string()))
            })
            .collect()
    }

    /// Notifies the last step crossed, such as footsteps.
    pub fn notifies(&self) -> &[AnimNotify] {
        &self.notifies
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::starter_graph;

    #[test]
    fn the_starter_plays_and_changes_state_with_its_parameter() {
        let mut preview = AnimPreview::new(&starter_graph()).unwrap();
        assert_eq!(preview.bones().len(), 9, "ten joints, one root");
        assert_eq!(
            preview.states(),
            vec![("locomotion".to_string(), "idle".to_string())]
        );
        let still = preview.bones();
        preview.set_float("speed", 3.0).unwrap();
        for _ in 0..30 {
            preview.step(1.0 / 30.0).unwrap();
        }
        assert_eq!(preview.states()[0].1, "moving");
        assert_ne!(preview.bones(), still, "the legs move");
        assert!(preview.time > 0.9);
        assert!(preview.set_float("missing", 1.0).is_err());
    }
}
