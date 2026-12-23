//! A game's source strings on disk: one folder per locale, named by its BCP-47 tag, holding
//! `*.ron` tables (`strings/<locale>/<feature>.ron`).

use std::path::{Path, PathBuf};

use euc_ui_core::{LocIssue, LocIssueKind, StringTable};

/// One source table's name (its path as it was reached) and text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceFile {
    pub name: String,
    pub text: String,
}

/// One locale's source tables.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocaleFiles {
    /// The folder's name.
    pub locale: String,
    /// Its `.ron` files at any depth, in path order.
    pub files: Vec<SourceFile>,
}

impl LocaleFiles {
    /// The files as one table. A file that is not a RON map of ids, or ids that collide, is an
    /// error issue naming the file; entries that are not valid messages are kept for the lint
    /// ([`StringTable::invalid`]).
    pub fn table(&self, issues: &mut Vec<LocIssue>) -> StringTable {
        let mut table = StringTable::new(self.locale.as_str());
        for file in &self.files {
            if let Err(err) = table.read_ron_lenient(&file.text) {
                let kind = LocIssueKind::Syntax(err.to_string());
                issues.push(LocIssue {
                    locale: self.locale.clone(),
                    id: file.name.clone(),
                    severity: kind.severity(),
                    kind,
                });
            }
        }
        table
    }
}

/// Why a strings folder could not be read.
#[derive(thiserror::Error, Debug)]
pub enum ReadError {
    /// The strings folder itself.
    #[error("{}: {error}", path.display())]
    Root {
        path: PathBuf,
        error: std::io::Error,
    },
    /// Something inside it.
    #[error("{}: {error}", path.display())]
    Inside {
        path: PathBuf,
        error: std::io::Error,
    },
}

/// Reads every locale folder under `dir`, in name order. Files beside the folders are ignored.
pub fn read_strings(dir: &Path) -> Result<Vec<LocaleFiles>, ReadError> {
    let read = std::fs::read_dir(dir).map_err(|error| ReadError::Root {
        path: dir.to_path_buf(),
        error,
    })?;
    let mut folders: Vec<PathBuf> = read
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    folders.sort();
    let mut out = Vec::new();
    for folder in folders {
        let mut paths = Vec::new();
        ron_files(&folder, &mut paths)?;
        let mut files = Vec::new();
        for path in paths {
            match std::fs::read_to_string(&path) {
                Ok(text) => files.push(SourceFile {
                    name: path.display().to_string(),
                    text,
                }),
                Err(error) => return Err(ReadError::Inside { path, error }),
            }
        }
        out.push(LocaleFiles {
            locale: folder
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            files,
        });
    }
    Ok(out)
}

/// Every `.ron` file under `dir`, sorted.
fn ron_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), ReadError> {
    let read = std::fs::read_dir(dir).map_err(|error| ReadError::Inside {
        path: dir.to_path_buf(),
        error,
    })?;
    let mut entries: Vec<PathBuf> = read.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            ron_files(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "ron") {
            out.push(path);
        }
    }
    Ok(())
}
