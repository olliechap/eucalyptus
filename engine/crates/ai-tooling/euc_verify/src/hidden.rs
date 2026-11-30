//! The gate runner's side of hidden variants (VER-38).
//!
//! A gate that declares `hidden_variants: true` runs the variants of the families its kind names
//! ([`families_for`]) when the gate host's environment configures a store and carries a signed
//! policy marker ([`euc_verify_harness::hidden::Setup`]). The runner fetches those variants only
//! to build a [`Guard`], and after the gate runs it checks everything the gate leaves for an
//! agent to read: every file in the run folder, each finding before it is filed, and the report
//! before it is written ([`GateHidden`]). What fails the check is withheld, and the gate fails
//! with a finding that names the variant by its id only (invariant 5).
//!
//! A gate that does not declare hidden variants gets none of the store's variables in its
//! process's environment, so only declared gates can run them.

use std::fs;
use std::path::{Path, PathBuf};

use euc_knowledge::ContextPack;
use euc_verify_harness::hidden::{
    Guard, Leak, Setup, ENV_NAMES, FUZZ_PREFIX, PROPERTY_PREFIX, SCENARIO_PREFIX,
};

use crate::finding::{FindingDraft, FindingKind};
use crate::gate::{Gate, GateKind};
use crate::VerifyError;

/// The most variant bytes one gate's guard holds.
pub const MAX_GATE_BYTES: usize = 256 << 20;

/// The family prefix a gate kind's hidden variants carry, or `None` when the kind has none.
pub fn families_for(kind: GateKind) -> Option<&'static str> {
    match kind {
        GateKind::Fuzz => Some(FUZZ_PREFIX),
        GateKind::Scenario | GateKind::Bot => Some(SCENARIO_PREFIX),
        GateKind::Property => Some(PROPERTY_PREFIX),
        _ => None,
    }
}

/// What one gate does about hidden variants: whether its process gets the store's variables,
/// the line its result carries, and the guard over what it leaves behind.
#[derive(Debug, Default)]
pub struct GateHidden {
    guard: Option<Guard>,
    line: Option<String>,
}

impl GateHidden {
    /// A gate without hidden variants: no variables, no line, nothing to guard.
    // mutants: equivalent off is the derived default by definition, so the default body is the same body
    pub fn off() -> Self {
        Self::default()
    }

    /// Whether the gate's process gets [`ENV_NAMES`] from the runner's environment.
    pub fn passes_env(&self) -> bool {
        self.guard.is_some()
    }

    /// The variables to take out of the gate's process environment.
    pub fn removed_env(&self) -> &'static [&'static str] {
        if self.passes_env() {
            &[]
        } else {
            ENV_NAMES
        }
    }

    /// The line for the gate's result: what ran, or why nothing did.
    pub fn line(&self) -> Option<&str> {
        self.line.as_deref()
    }

    pub fn guard(&self) -> Option<&Guard> {
        self.guard.as_ref()
    }

    /// Checks `text`; always passes when the gate runs no hidden variant.
    pub fn check(&self, text: &str) -> Result<(), Leak> {
        match &self.guard {
            Some(guard) => guard.check(text),
            None => Ok(()),
        }
    }

    /// Checks every text a finding draft carries.
    pub fn check_draft(&self, draft: &FindingDraft) -> Result<(), Leak> {
        self.check(&format!("{draft:?}"))
    }

    /// Checks a context pack's crate name and every excerpt. Whatever builds a pack from a
    /// hidden-variant run calls this before the pack leaves.
    pub fn check_pack(&self, pack: &ContextPack) -> Result<(), Leak> {
        self.check(&pack.crate_name)?;
        pack.excerpts.iter().try_for_each(|e| self.check(e))
    }

    /// Checks every file `gate` wrote in the run folder `dir` (`<gate>.*`, folders included)
    /// and overwrites each one that fails with a notice. Returns each withheld file, relative
    /// to `dir`, and what was found in it.
    pub fn scrub_run(&self, dir: &Path, gate: &Gate) -> Vec<(String, Leak)> {
        let Some(guard) = &self.guard else {
            return Vec::new();
        };
        let prefix = format!("{}.", gate.id);
        let mut files = Vec::new();
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                if entry.file_name().to_string_lossy().starts_with(&prefix) {
                    collect_files(&entry.path(), &mut files);
                }
            }
        }
        files.sort();
        let mut withheld = Vec::new();
        for path in files {
            let leak = match fs::read(&path) {
                Ok(bytes) => guard.check_bytes(&bytes),
                // A file that cannot be read cannot be shown either; leave it.
                Err(_) => Ok(()),
            };
            if let Err(leak) = leak {
                let notice = format!(
                    "withheld: this file held {leak}. Hidden-variant output never leaves the \
                     gate host (VER-38, verification invariant 5).\n"
                );
                if fs::write(&path, notice).is_err() {
                    let _ = fs::remove_file(&path);
                }
                let name = path
                    .strip_prefix(dir)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                withheld.push((name, leak));
            }
        }
        withheld
    }

    /// The finding a gate files when output was withheld: the files and the variant ids.
    pub fn withheld_draft(gate: &Gate, what: &str) -> FindingDraft {
        let mut draft = FindingDraft::new(
            FindingKind::GateFailure,
            format!(
                "{}: hidden-variant output withheld: {what}. The variant's source is kept off \
                 this machine's agents; rerun on the gate host to debug",
                gate.id
            ),
            vec![gate.id.to_string(), "hidden-variant output withheld".into()],
        );
        draft.gate = Some(gate.id.clone());
        draft
    }
}

fn collect_files(path: &Path, out: &mut Vec<PathBuf>) {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => {
            if let Ok(entries) = fs::read_dir(path) {
                for entry in entries.flatten() {
                    collect_files(&entry.path(), out);
                }
            }
        }
        Ok(meta) if meta.is_file() => out.push(path.to_path_buf()),
        _ => {}
    }
}

/// What `gate` does about hidden variants under `setup`. Fetches every variant of the gate's
/// families to build its guard; a store that fails to read is an error (the gate fails), and
/// a store that is not configured or not signed is a line (the gate runs without them).
pub fn prepare(setup: &Setup, gate: &Gate) -> Result<GateHidden, VerifyError> {
    if !gate.hidden_variants {
        return Ok(GateHidden::off());
    }
    let Some(store) = setup.store() else {
        return Ok(GateHidden {
            guard: None,
            line: Some(setup.line()),
        });
    };
    let Some(prefix) = families_for(gate.kind) else {
        return Ok(GateHidden {
            guard: None,
            line: Some(format!(
                "hidden variants: skipped, a {:?} gate has no hidden-variant family",
                gate.kind
            )),
        });
    };
    let hidden = |err: euc_verify_harness::hidden::HiddenError| {
        VerifyError::Hidden(format!("{}: {err}", gate.id))
    };
    let mut guard = Guard::for_store(store);
    let mut variants = 0usize;
    let mut bytes = 0usize;
    let mut families = 0usize;
    for family in store.families().map_err(hidden)? {
        if !family.as_str().starts_with(prefix) {
            continue;
        }
        families += 1;
        for variant in store.fetch_family(&family).map_err(hidden)? {
            bytes += variant.bytes().len();
            if bytes > MAX_GATE_BYTES {
                return Err(VerifyError::Hidden(format!(
                    "{}: the hidden variants of its families are over {MAX_GATE_BYTES} bytes",
                    gate.id
                )));
            }
            guard.with_variant(&variant);
            variants += 1;
        }
    }
    Ok(GateHidden {
        guard: Some(guard),
        line: Some(format!(
            "{}; {variants} variants in {families} {prefix}* families",
            setup.line()
        )),
    })
}
