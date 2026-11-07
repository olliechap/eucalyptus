//! Session locks: rules a game mode pushes for the length of a session. A lock pins a setting
//! to a value, keeps a number inside a range or forbids some choices. Locked rows stay on the
//! Settings screen, greyed or narrowed, with the reason; the player's stored value is kept for
//! when the lock lifts.

#[cfg(feature = "post")]
use euc_post::PostProfileRules;
use euc_reflect::settings::{Catalogue, Cond, Kind, SettingValue};
use euc_reflect::LocKey;

/// What a lock allows.
#[derive(Clone, Debug, PartialEq)]
pub enum LockRule {
    /// Only this value: the row is greyed.
    Value(SettingValue),
    /// A number from `min` to `max`: the row's slider is narrowed.
    Range { min: f64, max: f64 },
    /// Any value but these: the row's choice leaves them out.
    Forbid(Vec<SettingValue>),
}

/// One lock and the reason the screen shows for it.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionLock {
    pub key: String,
    pub rule: LockRule,
    /// A string the mode supplies, such as "Locked by the competitive rules".
    pub reason: LocKey,
}

/// The locks in force for a session.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionLocks {
    locks: Vec<SessionLock>,
}

fn same(a: &SettingValue, b: &SettingValue) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => (x - y).abs() < 1e-9,
        _ => a == b,
    }
}

impl SessionLocks {
    /// No locks.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a lock, replacing one on the same key.
    pub fn add(&mut self, key: &str, rule: LockRule, reason: LocKey) -> &mut Self {
        self.locks.retain(|l| l.key != key);
        self.locks.push(SessionLock {
            key: key.to_string(),
            rule,
            reason,
        });
        self
    }

    /// Pins `key` to `value`.
    pub fn pin(&mut self, key: &str, value: SettingValue, reason: LocKey) -> &mut Self {
        self.add(key, LockRule::Value(value), reason)
    }

    /// The locks a post profile's rules mean: a forbidden toggle is pinned off, a kept one on,
    /// forbidden choice values are left out, a range narrows its number. With the `post`
    /// feature, which a client's 3D `world` feature turns on (KERN-19).
    #[cfg(feature = "post")]
    pub fn from_post_rules(rules: &PostProfileRules, reason: LocKey) -> Self {
        let mut locks = Self::new();
        for f in &rules.forbid {
            match &f.value {
                None => {
                    locks.pin(&f.key, SettingValue::Bool(false), reason);
                }
                Some(v) => {
                    let mut values = match locks.get(&f.key).map(|l| &l.rule) {
                        Some(LockRule::Forbid(v)) => v.clone(),
                        _ => Vec::new(),
                    };
                    values.push(SettingValue::Text(v.clone()));
                    locks.add(&f.key, LockRule::Forbid(values), reason);
                }
            }
        }
        for k in &rules.keep_on {
            locks.pin(k, SettingValue::Bool(true), reason);
        }
        for r in &rules.ranges {
            locks.add(
                &r.key,
                LockRule::Range {
                    min: r.min,
                    max: r.max,
                },
                reason,
            );
        }
        locks
    }

    /// The locks a mode's settings rules mean: for every rule in `catalogue` whose `when`
    /// `applies` says holds (`On("gameplay.competitive")` for a competitive playlist), its
    /// `then` becomes a lock. `On`, `Off` and `Is` pin the row; `In` and `Not(Is)` leave choices
    /// out; `AtLeast` and `AtMost` narrow the row to the setting's own range. Rules of other
    /// shapes are left to the code that reads them.
    pub fn from_rules(
        catalogue: &Catalogue,
        applies: impl Fn(&Cond) -> bool,
        reason: LocKey,
    ) -> Self {
        let mut locks = Self::new();
        for (_, rule) in catalogue.rules() {
            if !applies(&rule.when) {
                continue;
            }
            let kind = |key: &str| catalogue.setting(key).map(|s| &s.kind);
            match &rule.then {
                Cond::On(key) => {
                    locks.pin(key, SettingValue::Bool(true), reason);
                }
                Cond::Off(key) => {
                    locks.pin(key, SettingValue::Bool(false), reason);
                }
                Cond::Is(key, value) => {
                    locks.pin(key, value.clone(), reason);
                }
                Cond::Not(inner) => {
                    if let Cond::Is(key, value) = inner.as_ref() {
                        locks.add(key, LockRule::Forbid(vec![value.clone()]), reason);
                    }
                }
                Cond::In(key, allowed) => {
                    if let Some(Kind::Choice(choices)) = kind(key) {
                        let forbid = choices
                            .iter()
                            .map(|c| SettingValue::Text(c.value.clone()))
                            .filter(|v| !allowed.iter().any(|a| same(a, v)))
                            .collect();
                        locks.add(key, LockRule::Forbid(forbid), reason);
                    }
                }
                Cond::AtLeast(key, bound) | Cond::AtMost(key, bound) => {
                    let (min, max) = match kind(key) {
                        Some(Kind::Int { min, max }) => (*min as f64, *max as f64),
                        Some(Kind::Float { min, max }) => (*min, *max),
                        _ => continue,
                    };
                    let (min, max) = match &rule.then {
                        Cond::AtLeast(..) => (bound.max(min), max),
                        _ => (min, bound.min(max)),
                    };
                    locks.add(key, LockRule::Range { min, max }, reason);
                }
                _ => {}
            }
        }
        locks
    }

    pub fn is_empty(&self) -> bool {
        self.locks.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &SessionLock> {
        self.locks.iter()
    }

    /// The lock on a key.
    pub fn get(&self, key: &str) -> Option<&SessionLock> {
        self.locks.iter().find(|l| l.key == key)
    }

    /// Whether the player may write `value` to `key`; the lock's reason when not. A pinned row
    /// takes no writes at all.
    pub fn check(&self, key: &str, value: &SettingValue) -> Result<(), LocKey> {
        let Some(lock) = self.get(key) else {
            return Ok(());
        };
        let ok = match &lock.rule {
            LockRule::Value(_) => false,
            LockRule::Range { min, max } => value.as_f64().is_some_and(|v| v >= *min && v <= *max),
            LockRule::Forbid(values) => !values.iter().any(|f| same(f, value)),
        };
        if ok {
            Ok(())
        } else {
            Err(lock.reason)
        }
    }

    /// The value in force for `key` when the player's is `value`: the pinned value, the value
    /// clamped into the range, or `fallback` for a forbidden choice.
    pub fn enforce(
        &self,
        key: &str,
        value: &SettingValue,
        fallback: &SettingValue,
    ) -> SettingValue {
        let Some(lock) = self.get(key) else {
            return value.clone();
        };
        match &lock.rule {
            LockRule::Value(v) => v.clone(),
            LockRule::Range { min, max } => match value {
                SettingValue::Int(i) => {
                    SettingValue::Int((*i as f64).clamp(*min, *max).round() as i64)
                }
                SettingValue::Float(f) => SettingValue::Float(f.clamp(*min, *max)),
                other => other.clone(),
            },
            LockRule::Forbid(values) if values.iter().any(|f| same(f, value)) => fallback.clone(),
            LockRule::Forbid(_) => value.clone(),
        }
    }
}

// Both tests build locks from post rules.
#[cfg(all(test, feature = "post"))]
mod tests {
    use super::*;

    #[test]
    fn post_rules_become_locks() {
        let reason = LocKey::from_id("mode.competitive.locked");
        let locks = SessionLocks::from_post_rules(&PostProfileRules::competitive(), reason);
        assert_eq!(
            locks.get("r.post.framegen").map(|l| &l.rule),
            Some(&LockRule::Value(SettingValue::Bool(false)))
        );
        assert!(
            locks
                .check("r.post.framegen", &SettingValue::Bool(false))
                .is_err(),
            "pinned"
        );
        assert!(locks
            .check("r.post.upscaler", &SettingValue::Text("ml".into()))
            .is_err());
        assert!(locks
            .check("r.post.upscaler", &SettingValue::Text("taau".into()))
            .is_ok());
        assert_eq!(
            locks.enforce(
                "r.post.exposure_compensation",
                &SettingValue::Float(-4.0),
                &SettingValue::Float(0.0)
            ),
            SettingValue::Float(-1.0)
        );
        assert_eq!(
            locks.enforce(
                "r.post.upscaler",
                &SettingValue::Text("ml".into()),
                &SettingValue::Text("auto".into())
            ),
            SettingValue::Text("auto".into())
        );
        assert!(locks.check("ui.scale", &SettingValue::Float(2.0)).is_ok());
    }

    #[test]
    fn combined_post_rules_lock_both_profiles() {
        let reason = LocKey::from_id("mode.competitive.locked");
        let rules = PostProfileRules::competitive().combine(&PostProfileRules::reduced_motion());
        let locks = SessionLocks::from_post_rules(&rules, reason);
        assert_eq!(
            locks.get("r.post.flash_limiter").map(|l| &l.rule),
            Some(&LockRule::Value(SettingValue::Bool(true)))
        );
        for key in ["r.post.mblur", "r.post.grain", "r.post.framegen"] {
            assert_eq!(
                locks.get(key).map(|l| &l.rule),
                Some(&LockRule::Value(SettingValue::Bool(false))),
                "{key}"
            );
        }
        assert_eq!(
            locks.enforce(
                "r.post.flash_limiter",
                &SettingValue::Bool(false),
                &SettingValue::Bool(true)
            ),
            SettingValue::Bool(true)
        );
    }
}
