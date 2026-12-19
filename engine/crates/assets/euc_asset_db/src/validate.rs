//! Validation rules: the one place dependency, provenance, licence, consent and budget
//! conformance is checked.
//!
//! Rules run at a [`Trigger`]. The pipeline runs `OnImport` rules when it imports a file,
//! `PreCook` rules before every cook and `PreShip` rules before a release cook, which refuses
//! to cook when any result is an [`Severity::Error`] or a [`Severity::ShipBlocker`].

use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::graph::{EdgeKind, EdgeMask};
use crate::id::AssetId;
use crate::provenance::{is_spdx_expression, Origin, OriginKind};
use crate::record::{types, AssetRecord};
use crate::{AssetDb, AssetDbError};

/// How bad a finding is. Ordered, so `Error > Warning`.
#[derive(
    Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default, Serialize, Deserialize,
)]
pub enum Severity {
    Info,
    Warning,
    #[default]
    Error,
    /// Blocks a release cook; development cooks report it.
    ShipBlocker,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Info => "info",
            Severity::Warning => "warning",
            Severity::Error => "error",
            Severity::ShipBlocker => "ship-blocker",
        }
    }
}

/// When a rule runs.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Trigger {
    OnSave,
    OnImport,
    PreCook,
    PreShip,
}

impl Trigger {
    fn bit(self) -> u8 {
        match self {
            Trigger::OnSave => 1,
            Trigger::OnImport => 2,
            Trigger::PreCook => 4,
            Trigger::PreShip => 8,
        }
    }
}

/// A set of [`Trigger`]s.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct TriggerMask(u8);

impl TriggerMask {
    pub const ALL: Self = Self(15);
    /// Import, pre-cook and pre-ship.
    pub const CONTENT: Self = Self(2 | 4 | 8);
    /// Pre-cook and pre-ship.
    pub const COOK: Self = Self(4 | 8);
    pub const SHIP: Self = Self(8);

    pub fn contains(self, trigger: Trigger) -> bool {
        self.0 & trigger.bit() != 0
    }
}

/// One finding about one asset.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ValidationResult {
    pub asset: AssetId,
    pub rule: String,
    pub severity: Severity,
    pub message: String,
}

impl ValidationResult {
    pub fn new(asset: AssetId, rule: &str, severity: Severity, message: impl Into<String>) -> Self {
        Self {
            asset,
            rule: rule.to_string(),
            severity,
            message: message.into(),
        }
    }
}

/// What a rule can see while it checks one record.
pub struct ValidationCtx<'a> {
    pub db: &'a AssetDb,
    pub trigger: Trigger,
    /// Every asset on a hard or build cycle.
    pub on_cycle: BTreeSet<AssetId>,
}

impl ValidationCtx<'_> {
    /// The record that holds provenance for `record`: itself, or its parent for a sub-asset.
    pub fn source_of<'r>(&'r self, record: &'r AssetRecord) -> &'r AssetRecord {
        record
            .parent
            .and_then(|parent| self.db.get(parent))
            .unwrap_or(record)
    }

    /// Warning in development cooks, a ship-blocker before a release.
    pub fn ship_gate(&self) -> Severity {
        if self.trigger == Trigger::PreShip {
            Severity::ShipBlocker
        } else {
            Severity::Warning
        }
    }
}

/// A validation rule. Rules are data-driven where they can be (budget profiles), and the
/// built-in set is in [`builtin_rules`].
pub trait ValidationRule: Send + Sync {
    /// Stable id: `budget.profile`.
    fn id(&self) -> &'static str;
    /// Type names it checks; empty checks every asset.
    fn applies_to(&self) -> &[&'static str] {
        &[]
    }
    fn triggers(&self) -> TriggerMask;
    fn check(&self, ctx: &ValidationCtx<'_>, record: &AssetRecord) -> Vec<ValidationResult>;
}

/// Limits for one class of asset. Loaded from `assetdb/budget_profiles.ron`.
///
/// An asset is checked against the profile its `.meta` names (`budget: Some("prop.large")`,
/// inherited by its sub-assets), or, when it names none, against every profile that selects
/// it: one whose `asset_types` lists its type and whose `paths` hold its source path, where
/// an empty list matches anything and a profile with neither list selects nothing. A named
/// profile with `asset_types` checks only those types.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BudgetProfile {
    pub name: String,
    #[serde(default)]
    pub asset_types: Vec<String>,
    /// Content path prefixes the profile covers, such as `meshes/hero/`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    /// `(metric, limit)`: `("triangles", 20000.0)`. Metric names are in [`crate::metrics`].
    pub limits: Vec<(String, f64)>,
    #[serde(default)]
    pub severity: Severity,
}

impl BudgetProfile {
    /// True when the profile checks an asset of `type_id` at source `path` that names no
    /// profile of its own.
    pub fn selects(&self, type_id: &str, path: Option<&str>) -> bool {
        if self.asset_types.is_empty() && self.paths.is_empty() {
            return false;
        }
        let typed = self.asset_types.is_empty() || self.asset_types.iter().any(|t| t == type_id);
        let placed = self.paths.is_empty()
            || path.is_some_and(|path| {
                self.paths
                    .iter()
                    .any(|prefix| path.starts_with(prefix.as_str()))
            });
        typed && placed
    }
}

/// Where a project keeps its budget profiles, relative to the project root.
pub const BUDGET_PROFILES_PATH: &str = "assetdb/budget_profiles.ron";

/// Reads a RON list of [`BudgetProfile`]s. A missing file is no profiles.
pub fn load_budget_profiles(path: &Path) -> Result<Vec<BudgetProfile>, AssetDbError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(AssetDbError::Io(format!("{}: {err}", path.display()))),
    };
    parse_budget_profiles(&text, &path.display().to_string())
}

pub fn parse_budget_profiles(text: &str, path: &str) -> Result<Vec<BudgetProfile>, AssetDbError> {
    let profiles: Vec<BudgetProfile> =
        ron::from_str(text).map_err(|err| AssetDbError::BadMeta {
            path: path.to_string(),
            reason: err.to_string(),
        })?;
    let mut names = BTreeSet::new();
    for profile in &profiles {
        if !names.insert(profile.name.as_str()) {
            return Err(AssetDbError::BadMeta {
                path: path.to_string(),
                reason: format!("budget profile `{}` is listed twice", profile.name),
            });
        }
    }
    Ok(profiles)
}

/// Every built-in rule.
pub fn builtin_rules() -> Vec<Box<dyn ValidationRule>> {
    vec![
        Box::new(MissingDependencies),
        Box::new(HardCycles),
        Box::new(ProvenanceRequired),
        Box::new(LicenceRequired),
        Box::new(GeneratedApproval),
        Box::new(ThirdPartyProvenance),
        Box::new(ConsentRequired),
        Box::new(BudgetRule),
        Box::new(DevOnlyReferences),
        Box::new(DuplicateContent),
    ]
}

/// The engine's budget classes for generated props and foliage (ADB-06). An asset whose
/// `.meta` names one of them (`budget: Some("foliage.tree")`) is checked against it when the
/// project's `assetdb/budget_profiles.ron` has no profile of that name; a project profile of
/// the same name replaces it. They select nothing by themselves (no types, no paths). Limits
/// are per mesh (`triangles`, `vertices`) and per texture (`texture_px`), at warning
/// severity, so an over-budget asset in a batch is reported, not refused; a project that
/// wants a cook to stop copies the class and raises its severity.
pub fn builtin_budget_profiles() -> Vec<BudgetProfile> {
    // (name, triangles, vertices, texture_px)
    const CLASSES: [(&str, f64, f64, f64); 7] = [
        ("prop.small", 5_000.0, 7_500.0, 1024.0),
        ("prop.medium", 20_000.0, 30_000.0, 2048.0),
        ("prop.large", 60_000.0, 90_000.0, 4096.0),
        ("foliage.tree", 30_000.0, 45_000.0, 2048.0),
        ("foliage.bush", 6_000.0, 9_000.0, 1024.0),
        ("foliage.rock", 4_000.0, 6_000.0, 1024.0),
        ("foliage.ground_cover", 600.0, 900.0, 512.0),
    ];
    CLASSES
        .iter()
        .map(|&(name, triangles, vertices, texture_px)| BudgetProfile {
            name: name.to_string(),
            asset_types: Vec::new(),
            paths: Vec::new(),
            limits: vec![
                (crate::metrics::TRIANGLES.to_string(), triangles),
                (crate::metrics::VERTICES.to_string(), vertices),
                (crate::metrics::TEXTURE_PX.to_string(), texture_px),
            ],
            severity: Severity::Warning,
        })
        .collect()
}

static BUILTIN_BUDGETS: std::sync::LazyLock<Vec<BudgetProfile>> =
    std::sync::LazyLock::new(builtin_budget_profiles);

/// `content.duplicate`: a source whose bytes are the same as an older source's (ADB-06), at
/// the severity `assetdb.duplicate_severity` sets. The oldest of a group (the first id, see
/// [`AssetDb::duplicates`]) is not reported; each other one names it. Delete the copy and
/// point its referrers at the one kept.
pub struct DuplicateContent;

impl ValidationRule for DuplicateContent {
    fn id(&self) -> &'static str {
        "content.duplicate"
    }
    fn triggers(&self) -> TriggerMask {
        TriggerMask::ALL
    }
    fn check(&self, ctx: &ValidationCtx<'_>, record: &AssetRecord) -> Vec<ValidationResult> {
        if record.parent.is_some() {
            return Vec::new();
        }
        let others = ctx.db.same_bytes(record.id);
        match others.first() {
            Some(kept) if *kept < record.id => vec![ValidationResult::new(
                record.id,
                self.id(),
                ctx.db.settings().duplicate_severity,
                format!(
                    "the same bytes as {} ({} cop{} in all); keep that one and point this file's referrers at it",
                    ctx.db.display_path(*kept),
                    others.len() + 1,
                    if others.len() + 1 == 1 { "y" } else { "ies" },
                ),
            )],
            _ => Vec::new(),
        }
    }
}

/// `deps.missing`: an edge to an asset the database does not know.
pub struct MissingDependencies;

impl ValidationRule for MissingDependencies {
    fn id(&self) -> &'static str {
        "deps.missing"
    }
    fn triggers(&self) -> TriggerMask {
        TriggerMask::ALL
    }
    fn check(&self, ctx: &ValidationCtx<'_>, record: &AssetRecord) -> Vec<ValidationResult> {
        ctx.db
            .graph()
            .edges(record.id)
            .into_iter()
            .filter(|(to, _)| ctx.db.get(*to).is_none())
            .map(|(to, kind)| {
                ValidationResult::new(
                    record.id,
                    self.id(),
                    Severity::Error,
                    format!("{kind:?} dependency {to} is not in the database"),
                )
            })
            .collect()
    }
}

/// `deps.hard_cycle`: a hard or build cycle, which a cook cannot order.
pub struct HardCycles;

impl ValidationRule for HardCycles {
    fn id(&self) -> &'static str {
        "deps.hard_cycle"
    }
    fn triggers(&self) -> TriggerMask {
        TriggerMask::ALL
    }
    fn check(&self, ctx: &ValidationCtx<'_>, record: &AssetRecord) -> Vec<ValidationResult> {
        if ctx.on_cycle.contains(&record.id) {
            vec![ValidationResult::new(
                record.id,
                self.id(),
                Severity::Error,
                "on a cycle of hard or build dependencies",
            )]
        } else {
            Vec::new()
        }
    }
}

/// `provenance.required`: agent and generated entries name their task or run and a licence.
pub struct ProvenanceRequired;

impl ValidationRule for ProvenanceRequired {
    fn id(&self) -> &'static str {
        "provenance.required"
    }
    fn triggers(&self) -> TriggerMask {
        TriggerMask::CONTENT
    }
    fn check(&self, _ctx: &ValidationCtx<'_>, record: &AssetRecord) -> Vec<ValidationResult> {
        let mut out = Vec::new();
        for entry in &record.provenance.entries {
            let missing = match &entry.origin {
                Origin::Generated { task, run, .. } if task.is_none() && run.is_none() => {
                    Some("a generated entry names no task or run")
                }
                Origin::Agent { run, .. } if run.is_empty() => Some("an agent entry names no run"),
                _ => None,
            };
            if let Some(message) = missing {
                out.push(ValidationResult::new(
                    record.id,
                    self.id(),
                    Severity::Error,
                    message,
                ));
            }
            if matches!(
                entry.origin.kind(),
                OriginKind::Generated | OriginKind::Agent
            ) && !is_spdx_expression(&entry.licence)
            {
                out.push(ValidationResult::new(
                    record.id,
                    self.id(),
                    Severity::Error,
                    format!(
                        "{:?} entry has no SPDX licence (`{}`)",
                        entry.origin.kind(),
                        entry.licence
                    ),
                ));
            }
        }
        out
    }
}

/// `licence.required`: the current bytes of a source have provenance with an SPDX licence.
pub struct LicenceRequired;

impl ValidationRule for LicenceRequired {
    fn id(&self) -> &'static str {
        "licence.required"
    }
    fn triggers(&self) -> TriggerMask {
        TriggerMask::COOK
    }
    fn check(&self, ctx: &ValidationCtx<'_>, record: &AssetRecord) -> Vec<ValidationResult> {
        let Some(hash) = record.source_hash else {
            return Vec::new();
        };
        if record.parent.is_some() || record.type_id == types::FILE {
            return Vec::new();
        }
        let message = match record.provenance.for_hash(hash) {
            None if record.provenance.is_empty() => "no provenance or licence".to_string(),
            None => "no provenance entry for the current bytes".to_string(),
            Some(entry) if !is_spdx_expression(&entry.licence) => {
                format!("licence `{}` is not an SPDX expression", entry.licence)
            }
            Some(_) => return Vec::new(),
        };
        vec![ValidationResult::new(
            record.id,
            self.id(),
            ctx.ship_gate(),
            message,
        )]
    }
}

/// `generated.approval`: harness-made bytes ship only after a person approves them on the
/// task board.
pub struct GeneratedApproval;

impl ValidationRule for GeneratedApproval {
    fn id(&self) -> &'static str {
        "generated.approval"
    }
    fn triggers(&self) -> TriggerMask {
        TriggerMask::CONTENT
    }
    fn check(&self, ctx: &ValidationCtx<'_>, record: &AssetRecord) -> Vec<ValidationResult> {
        let Some(hash) = record.source_hash else {
            return Vec::new();
        };
        match record.provenance.generated_approval_gap(hash) {
            Some(gap) => vec![ValidationResult::new(
                record.id,
                self.id(),
                ctx.ship_gate(),
                gap,
            )],
            None => Vec::new(),
        }
    }
}

/// `provenance.third_party`: bought or downloaded content names the page it came from and an
/// SPDX licence, and ships only once a person has checked them and approved those bytes on
/// the task board. Before a release an unapproved entry is a ship-blocker; before other cooks
/// it is a note.
pub struct ThirdPartyProvenance;

impl ValidationRule for ThirdPartyProvenance {
    fn id(&self) -> &'static str {
        "provenance.third_party"
    }
    fn triggers(&self) -> TriggerMask {
        TriggerMask::CONTENT
    }
    fn check(&self, ctx: &ValidationCtx<'_>, record: &AssetRecord) -> Vec<ValidationResult> {
        let mut out = Vec::new();
        for entry in &record.provenance.entries {
            let Origin::ThirdParty { source_url, .. } = &entry.origin else {
                continue;
            };
            if source_url.trim().is_empty() {
                out.push(ValidationResult::new(
                    record.id,
                    self.id(),
                    Severity::Error,
                    "a third-party entry names no source URL",
                ));
            }
            if !is_spdx_expression(&entry.licence) {
                out.push(ValidationResult::new(
                    record.id,
                    self.id(),
                    Severity::Error,
                    format!(
                        "a third-party entry has no SPDX licence (`{}`)",
                        entry.licence
                    ),
                ));
            }
        }
        let current = record
            .source_hash
            .and_then(|hash| record.provenance.for_hash(hash));
        if let Some(entry) = current
            && matches!(entry.origin, Origin::ThirdParty { .. })
            && entry.approved_by.is_none()
        {
            let severity = if ctx.trigger == Trigger::PreShip {
                Severity::ShipBlocker
            } else {
                Severity::Info
            };
            out.push(ValidationResult::new(
                    record.id,
                    self.id(),
                    severity,
                    "third-party content is not approved; a person checks its source and licence and marks its review task done",
                ));
        }
        out
    }
}

/// Tags that mark a recorded voice or a real person's likeness.
pub const CONSENT_TAGS: [&str; 2] = ["voice", "likeness"];

/// `consent.required`: voice and likeness assets carry a consent record.
pub struct ConsentRequired;

impl ValidationRule for ConsentRequired {
    fn id(&self) -> &'static str {
        "consent.required"
    }
    fn triggers(&self) -> TriggerMask {
        TriggerMask::CONTENT
    }
    fn check(&self, ctx: &ValidationCtx<'_>, record: &AssetRecord) -> Vec<ValidationResult> {
        if record.parent.is_some()
            || !record
                .tags
                .iter()
                .any(|tag| CONSENT_TAGS.contains(&tag.as_str()))
        {
            return Vec::new();
        }
        let consented = record
            .source_hash
            .and_then(|hash| record.provenance.for_hash(hash))
            .or_else(|| record.provenance.latest())
            .is_some_and(|entry| entry.consent.as_deref().is_some_and(|c| !c.is_empty()));
        if consented {
            return Vec::new();
        }
        let severity = if ctx.trigger == Trigger::OnImport {
            Severity::Warning
        } else {
            Severity::Error
        };
        vec![ValidationResult::new(
            record.id,
            self.id(),
            severity,
            "a voice or likeness asset needs a consent record",
        )]
    }
}

/// `budget.profile`: extracted metrics within the asset's budget profile.
pub struct BudgetRule;

impl ValidationRule for BudgetRule {
    fn id(&self) -> &'static str {
        "budget.profile"
    }
    fn triggers(&self) -> TriggerMask {
        TriggerMask::CONTENT
    }
    fn check(&self, ctx: &ValidationCtx<'_>, record: &AssetRecord) -> Vec<ValidationResult> {
        let named = record
            .budget
            .clone()
            .or_else(|| ctx.source_of(record).budget.clone());
        let profiles = ctx.db.budget_profiles();
        let applicable: Vec<&BudgetProfile> = match &named {
            Some(name) => match profiles
                .iter()
                .find(|profile| &profile.name == name)
                .or_else(|| BUILTIN_BUDGETS.iter().find(|profile| &profile.name == name))
            {
                Some(profile)
                    if profile.asset_types.is_empty()
                        || profile.asset_types.contains(&record.type_id) =>
                {
                    vec![profile]
                }
                Some(_) => Vec::new(),
                None if record.parent.is_none() => {
                    return vec![ValidationResult::new(
                        record.id,
                        self.id(),
                        Severity::Warning,
                        format!("budget profile `{name}` is not in {BUDGET_PROFILES_PATH}"),
                    )]
                }
                None => Vec::new(),
            },
            None => {
                let path = ctx.source_of(record).source_path.as_deref();
                profiles
                    .iter()
                    .filter(|profile| profile.selects(&record.type_id, path))
                    .collect()
            }
        };
        let mut out = Vec::new();
        for profile in applicable {
            for (metric, limit) in &profile.limits {
                if let Some(actual) = record.metric(metric)
                    && actual > *limit
                {
                    out.push(ValidationResult::new(
                        record.id,
                        self.id(),
                        profile.severity,
                        format!(
                            "{metric} {actual} is over {limit} (budget profile {})",
                            profile.name
                        ),
                    ));
                }
            }
        }
        out
    }
}

/// `deps.dev_only`: shipping content must not hard-reference anything under `dev/`.
pub struct DevOnlyReferences;

fn is_dev_path(path: &str) -> bool {
    path.starts_with("dev/") || path.contains("/dev/")
}

impl ValidationRule for DevOnlyReferences {
    fn id(&self) -> &'static str {
        "deps.dev_only"
    }
    fn triggers(&self) -> TriggerMask {
        TriggerMask::SHIP
    }
    fn check(&self, ctx: &ValidationCtx<'_>, record: &AssetRecord) -> Vec<ValidationResult> {
        if is_dev_path(&ctx.db.display_path(record.id)) {
            return Vec::new();
        }
        ctx.db
            .graph()
            .dependencies(record.id, EdgeMask::HARD)
            .into_iter()
            .map(|to| (to, ctx.db.display_path(to)))
            .filter(|(_, path)| is_dev_path(path))
            .map(|(to, path)| {
                ValidationResult::new(
                    record.id,
                    self.id(),
                    Severity::ShipBlocker,
                    format!("hard reference to dev-only {path} ({to})"),
                )
            })
            .collect()
    }
}

/// Members of every hard or build cycle, from the graph's cycle index (no pass over the
/// graph).
pub(crate) fn cycle_members(db: &AssetDb) -> BTreeSet<AssetId> {
    db.graph().cook_cycles().into_iter().flatten().collect()
}

/// Edge kinds as words, for messages.
pub fn edge_word(kind: EdgeKind) -> &'static str {
    match kind {
        EdgeKind::Hard => "hard",
        EdgeKind::Soft => "soft",
        EdgeKind::Build => "build",
    }
}

/// The results of one validation run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ValidationReport {
    pub trigger: Option<Trigger>,
    pub results: Vec<ValidationResult>,
}

impl ValidationReport {
    /// True when any result is an error or a ship-blocker.
    pub fn blocks(&self) -> bool {
        self.results
            .iter()
            .any(|result| result.severity >= Severity::Error)
    }

    pub fn worst(&self) -> Option<Severity> {
        self.results.iter().map(|result| result.severity).max()
    }

    pub fn for_asset(&self, id: AssetId) -> impl Iterator<Item = &ValidationResult> {
        self.results.iter().filter(move |result| result.asset == id)
    }

    pub fn count(&self, severity: Severity) -> usize {
        self.results
            .iter()
            .filter(|result| result.severity == severity)
            .count()
    }
}
