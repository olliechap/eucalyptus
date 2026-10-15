//! Clips, a blend, a state machine, and a foot reach clamp.
//! Motion matching and authored performances are still to do.

#![forbid(unsafe_code)]

#[derive(Clone, Debug)]
pub struct Clip {
    pub times: Vec<f32>,
    pub values: Vec<f32>,
}

impl Clip {
    pub fn sample(&self, time: f32) -> f32 {
        if self.times.is_empty() || self.values.is_empty() {
            return 0.0;
        }
        if time <= self.times[0] {
            return self.values[0];
        }
        for index in 1..self.times.len().min(self.values.len()) {
            if time <= self.times[index] {
                let span = (self.times[index] - self.times[index - 1]).max(f32::EPSILON);
                let t = (time - self.times[index - 1]) / span;
                return self.values[index - 1] + (self.values[index] - self.values[index - 1]) * t;
            }
        }
        *self.values.last().unwrap_or(&0.0)
    }
}

pub fn blend(a: f32, b: f32, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    a + (b - a) * t
}

#[derive(Clone, Debug)]
pub struct AnimMachine {
    pub states: Vec<&'static str>,
    pub current: usize,
}

impl AnimMachine {
    pub fn transition(&mut self, to: usize) -> bool {
        if to >= self.states.len() {
            return false;
        }
        self.current = to;
        true
    }
}

pub fn foot_reach(hip: f32, target: f32, leg_length: f32) -> f32 {
    let delta = target - hip;
    let limit = leg_length.abs();
    hip + delta.clamp(-limit, limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_blend_state_and_ik() {
        let clip = Clip {
            times: vec![0.0, 1.0],
            values: vec![0.0, 10.0],
        };
        assert!((clip.sample(0.5) - 5.0).abs() < 1e-4);
        assert!((blend(0.0, 10.0, 0.25) - 2.5).abs() < 1e-4);
        let mut machine = AnimMachine {
            states: vec!["idle", "move"],
            current: 0,
        };
        assert!(machine.transition(1));
        assert_eq!(machine.states[machine.current], "move");
        assert!((foot_reach(1.0, 5.0, 1.5) - 2.5).abs() < 1e-4);
    }
}
