//! Post profile rules: the data a game mode ships to say which post settings it forbids and
//! which ranges it allows. The competitive profile forbids what costs latency or hides targets
//! (frame generation, depth of field, motion blur, the ML upscaler, grain, chromatic aberration,
//! vignette, lens flare) and keeps exposure compensation and dynamic resolution in readable
//! ranges. Rules are enforced in one place ([`PostProfileRules::check`]); player settings turns
//! the same rules into session locks so the menu shows them greyed with the reason.

use euc_reflect::settings::SettingValue;
use serde::{Deserialize, Serialize};

/// A setting the rules refuse: what was asked and why it is refused.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[error("{profile} forbids {key} = {value}: {why}")]
pub struct ProfileViolation {
    pub profile: String,
    pub key: String,
    pub value: String,
    pub why: String,
}

/// One forbidden value: a toggle that must stay off (`value: None`), or one value of a choice.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Forbid {
    pub key: String,
    #[serde(default)]
    pub value: Option<String>,
}

/// One allowed range of a number setting.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Range {
    pub key: String,
    pub min: f64,
    pub max: f64,
}

/// A profile's rules, as a game mode ships them (RON).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PostProfileRules {
    pub name: String,
    #[serde(default)]
    pub forbid: Vec<Forbid>,
    #[serde(default)]
    pub ranges: Vec<Range>,
}

/// The competitive profile's rules in their shipped form.
pub const COMPETITIVE_RULES: &str = r#"(
    name: "competitive",
    forbid: [
        (key: "r.post.framegen"),
        (key: "r.post.dof"),
        (key: "r.post.mblur"),
        (key: "r.post.upscaler", value: Some("ml")),
        (key: "r.post.grain"),
        (key: "r.post.chromatic_aberration"),
        (key: "r.post.vignette"),
        (key: "r.post.lens_flare"),
    ],
    ranges: [
        (key: "r.post.exposure_compensation", min: -1.0, max: 1.0),
        (key: "r.post.drs_min_scale", min: 0.67, max: 1.0),
        (key: "r.post.drs_target_ms", min: 1.0, max: 7.5),
    ],
)"#;

impl PostProfileRules {
    /// Reads rules from RON.
    pub fn from_ron(text: &str) -> Result<Self, String> {
        ron::from_str(text).map_err(|e| e.to_string())
    }

    /// The competitive profile ([`COMPETITIVE_RULES`]).
    pub fn competitive() -> Self {
        // The constant is checked by a test; an empty rule set is the fallback, never a panic.
        Self::from_ron(COMPETITIVE_RULES).unwrap_or(Self {
            name: "competitive".into(),
            forbid: Vec::new(),
            ranges: Vec::new(),
        })
    }

    /// Whether `value` is allowed for `key`.
    pub fn check(&self, key: &str, value: &SettingValue) -> Result<(), ProfileViolation> {
        let refuse = |why: String| ProfileViolation {
            profile: self.name.clone(),
            key: key.to_string(),
            value: show(value),
            why,
        };
        for f in self.forbid.iter().filter(|f| f.key == key) {
            match (&f.value, value) {
                (None, SettingValue::Bool(true)) => return Err(refuse("it must stay off".into())),
                (Some(v), SettingValue::Text(t)) if v == t => {
                    return Err(refuse(format!("{v} is not allowed")))
                }
                _ => {}
            }
        }
        if let Some(r) = self.ranges.iter().find(|r| r.key == key) {
            if let Some(v) = value.as_f64() {
                if v < r.min || v > r.max {
                    return Err(refuse(format!("it must be from {} to {}", r.min, r.max)));
                }
            }
        }
        Ok(())
    }

    /// The nearest allowed value: a forbidden toggle turns off, a number is clamped into its
    /// range. A forbidden choice value has no nearest value (`None`); the setting keeps its
    /// last allowed one.
    pub fn nearest(&self, key: &str, value: &SettingValue) -> Option<SettingValue> {
        if self.check(key, value).is_ok() {
            return Some(value.clone());
        }
        match value {
            SettingValue::Bool(_) => Some(SettingValue::Bool(false)),
            SettingValue::Int(i) => self
                .ranges
                .iter()
                .find(|r| r.key == key)
                .map(|r| SettingValue::Int((*i as f64).clamp(r.min, r.max).round() as i64)),
            SettingValue::Float(f) => self
                .ranges
                .iter()
                .find(|r| r.key == key)
                .map(|r| SettingValue::Float(f.clamp(r.min, r.max))),
            SettingValue::Text(_) => None,
        }
    }

    /// Every key the rules mention.
    pub fn keys(&self) -> Vec<&str> {
        let mut keys: Vec<&str> = self
            .forbid
            .iter()
            .map(|f| f.key.as_str())
            .chain(self.ranges.iter().map(|r| r.key.as_str()))
            .collect();
        keys.sort_unstable();
        keys.dedup();
        keys
    }

    /// A hash of the rules for integrity reports: FNV-1a over their RON form, so the same rules
    /// hash the same on every machine and a changed rule changes it.
    pub fn hash(&self) -> u64 {
        let text = ron::to_string(self).unwrap_or_default();
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in text.as_bytes() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h
    }
}

fn show(value: &SettingValue) -> String {
    match value {
        SettingValue::Bool(b) => b.to_string(),
        SettingValue::Int(i) => i.to_string(),
        SettingValue::Float(f) => f.to_string(),
        SettingValue::Text(t) => t.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn competitive_rules_refuse_what_hurts_visibility_and_clamp_ranges() {
        let r = PostProfileRules::competitive();
        assert_eq!(r.forbid.len(), 8, "the shipped rules read");
        assert!(r
            .check("r.post.framegen", &SettingValue::Bool(true))
            .is_err());
        assert!(r
            .check("r.post.framegen", &SettingValue::Bool(false))
            .is_ok());
        assert!(r
            .check("r.post.upscaler", &SettingValue::Text("ml".into()))
            .is_err());
        assert!(r
            .check("r.post.upscaler", &SettingValue::Text("taau".into()))
            .is_ok());
        assert!(
            r.check("r.post.sharpen", &SettingValue::Float(1.0)).is_ok(),
            "sharpening allowed"
        );
        let e = r
            .check("r.post.exposure_compensation", &SettingValue::Float(3.0))
            .unwrap_err();
        assert!(e.to_string().contains("competitive"), "{e}");
        assert_eq!(
            r.nearest("r.post.exposure_compensation", &SettingValue::Float(3.0)),
            Some(SettingValue::Float(1.0))
        );
        assert_eq!(
            r.nearest("r.post.dof", &SettingValue::Bool(true)),
            Some(SettingValue::Bool(false))
        );
        assert_eq!(
            r.nearest("r.post.upscaler", &SettingValue::Text("ml".into())),
            None
        );
        assert!(r.keys().contains(&"r.post.drs_min_scale"));
        let mut changed = r.clone();
        changed.ranges[0].max = 2.0;
        assert_ne!(r.hash(), changed.hash());
        assert_eq!(r.hash(), PostProfileRules::competitive().hash());
    }
}
