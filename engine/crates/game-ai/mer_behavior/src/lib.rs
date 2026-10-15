//! A crowd score. There is no combat brain in this slice.

#![forbid(unsafe_code)]

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CrowdScore {
    pub total: i32,
}

impl CrowdScore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn award(&mut self, points: i32) {
        self.total = self.total.saturating_add(points.max(0));
    }
}

pub fn combat_enabled() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn score_accumulates_and_combat_stays_off() {
        let mut score = CrowdScore::new();
        score.award(2);
        score.award(-5);
        assert_eq!(score.total, 2);
        assert!(!combat_enabled());
    }
}
