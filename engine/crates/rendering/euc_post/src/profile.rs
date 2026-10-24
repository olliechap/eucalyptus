//! Post profile rules: the data a game mode ships to say which post settings it forbids and
//! which ranges it allows. The competitive profile forbids what costs latency or hides targets
//! (frame generation, depth of field, motion blur, the ML upscaler, grain, chromatic aberration,
//! vignette, lens flare) and keeps exposure compensation and dynamic resolution in readable
//! ranges. The reduced-motion profile forbids what moves on its own or smears motion (motion blur,
//! animated grain, lens flare ghosts) and keeps the flash limiter on. Profiles combine with
//! [`PostProfileRules::combine`], where the stricter rule wins. Rules are enforced in one place
//! ([`PostProfileRules::check`]); player settings turns the same rules into session locks so the
//! menu shows them greyed with the reason.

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
    /// Toggles that must stay on.
    #[serde(default)]
    pub keep_on: Vec<String>,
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
        (key: "r.post.scale", min: 0.67, max: 1.0),
        (key: "r.post.drs_min_scale", min: 0.67, max: 1.0),
        (key: "r.post.drs_target_ms", min: 1.0, max: 7.5),
    ],
)"#;

/// The reduced-motion profile's rules in their shipped form. Player settings' `ui.reduced_motion`
/// turns it on over any other profile.
pub const REDUCED_MOTION_RULES: &str = r#"(
    name: "reduced motion",
    forbid: [
        (key: "r.post.mblur"),
        (key: "r.post.grain"),
        (key: "r.post.lens_flare"),
    ],
    keep_on: ["r.post.flash_limiter"],
)"#;

impl PostProfileRules {
    /// Reads rules from RON.
    pub fn from_ron(text: &str) -> Result<Self, String> {
        ron::from_str(text).map_err(|e| e.to_string())
    }

    /// The competitive profile ([`COMPETITIVE_RULES`]).
    pub fn competitive() -> Self {
        Self::shipped(COMPETITIVE_RULES, "competitive")
    }

    /// The reduced-motion profile ([`REDUCED_MOTION_RULES`]).
    pub fn reduced_motion() -> Self {
        Self::shipped(REDUCED_MOTION_RULES, "reduced motion")
    }

    // The constants are checked by tests; an empty rule set is the fallback, never a panic.
    fn shipped(text: &str, name: &str) -> Self {
        Self::from_ron(text).unwrap_or(Self {
            name: name.into(),
            forbid: Vec::new(),
            ranges: Vec::new(),
            keep_on: Vec::new(),
        })
    }

    /// Both profiles at once, the stricter rule winning: every forbidden value and kept toggle of
    /// either, and each range narrowed to where both allow it. Ranges that do not overlap meet
    /// at the nearer edge of `other`'s, so the result is never empty. The order of the two only
    /// changes the name and that edge case.
    pub fn combine(&self, other: &Self) -> Self {
        let mut out = self.clone();
        out.name = format!("{} and {}", self.name, other.name);
        for f in &other.forbid {
            if !out.forbid.contains(f) {
                out.forbid.push(f.clone());
            }
        }
        for k in &other.keep_on {
            if !out.keep_on.contains(k) {
                out.keep_on.push(k.clone());
            }
        }
        for r in &other.ranges {
            match out.ranges.iter_mut().find(|o| o.key == r.key) {
                Some(o) => {
                    let min = o.min.max(r.min);
                    let max = o.max.min(r.max);
                    (o.min, o.max) = if min <= max {
                        (min, max)
                    } else if min > r.max {
                        (r.max, r.max)
                    } else {
                        (r.min, r.min)
                    };
                }
                None => out.ranges.push(r.clone()),
            }
        }
        out
    }

    /// Whether `value` is allowed for `key`.
    pub fn check(&self, key: &str, value: &SettingValue) -> Result<(), ProfileViolation> {
        let refuse = |why: String| ProfileViolation {
            profile: self.name.clone(),
            key: key.to_string(),
            value: show(value),
            why,
        };
        if value == &SettingValue::Bool(false) && self.keep_on.iter().any(|k| k == key) {
            return Err(refuse("it must stay on".into()));
        }
        for f in self.forbid.iter().filter(|f| f.key == key) {
            match (&f.value, value) {
                (None, SettingValue::Bool(true)) => return Err(refuse("it must stay off".into())),
                (Some(v), SettingValue::Text(t)) if v == t => {
                    return Err(refuse(format!("{v} is not allowed")))
                }
                _ => {}
            }
        }
        if let Some(r) = self.ranges.iter().find(|r| r.key == key)
            && let Some(v) = value.as_f64()
            && (v < r.min || v > r.max)
        {
            return Err(refuse(format!("it must be from {} to {}", r.min, r.max)));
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
            SettingValue::Bool(b) => Some(SettingValue::Bool(!b)),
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
            .chain(self.keep_on.iter().map(String::as_str))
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

    #[test]
    fn reduced_motion_rules_refuse_motion_and_keep_the_flash_limiter() {
        let r = PostProfileRules::reduced_motion();
        assert_eq!(
            (r.forbid.len(), r.keep_on.len()),
            (3, 1),
            "the shipped rules read"
        );
        for key in ["r.post.mblur", "r.post.grain", "r.post.lens_flare"] {
            assert!(r.check(key, &SettingValue::Bool(true)).is_err(), "{key}");
            assert!(r.check(key, &SettingValue::Bool(false)).is_ok(), "{key}");
        }
        let e = r
            .check("r.post.flash_limiter", &SettingValue::Bool(false))
            .unwrap_err();
        assert!(e.to_string().contains("reduced motion"), "{e}");
        assert!(e.to_string().contains("stay on"), "{e}");
        assert_eq!(
            r.nearest("r.post.flash_limiter", &SettingValue::Bool(false)),
            Some(SettingValue::Bool(true))
        );
        assert!(r.check("r.post.dof", &SettingValue::Bool(true)).is_ok());
        assert!(r.keys().contains(&"r.post.flash_limiter"));
    }

    #[test]
    fn profiles_combine_with_the_stricter_rule_winning() {
        let c = PostProfileRules::competitive();
        let m = PostProfileRules::reduced_motion();
        let both = c.combine(&m);
        assert_eq!(both.name, "competitive and reduced motion");
        // Everything either refuses, the other way round as well.
        for rules in [&both, &m.combine(&c)] {
            for (key, value) in [
                ("r.post.framegen", SettingValue::Bool(true)),
                ("r.post.mblur", SettingValue::Bool(true)),
                ("r.post.lens_flare", SettingValue::Bool(true)),
                ("r.post.grain", SettingValue::Bool(true)),
                ("r.post.flash_limiter", SettingValue::Bool(false)),
                ("r.post.upscaler", SettingValue::Text("ml".into())),
                ("r.post.exposure_compensation", SettingValue::Float(2.0)),
            ] {
                assert!(rules.check(key, &value).is_err(), "{key}");
            }
            assert!(rules
                .check("r.post.exposure_compensation", &SettingValue::Float(0.5))
                .is_ok());
            assert_eq!(
                rules.forbid.len(),
                8,
                "competitive already forbids all three"
            );
        }
        // Ranges narrow to their overlap.
        let narrow = PostProfileRules::from_ron(
            r#"(name: "dim", ranges: [(key: "r.post.exposure_compensation", min: -3.0, max: 0.5)])"#,
        )
        .unwrap();
        let r = &c.combine(&narrow).ranges[0];
        assert_eq!((r.min, r.max), (-1.0, 0.5));
        // Combining with itself changes nothing but the name.
        let mut same = c.combine(&c);
        same.name = c.name.clone();
        assert_eq!(same, c);
    }
}
