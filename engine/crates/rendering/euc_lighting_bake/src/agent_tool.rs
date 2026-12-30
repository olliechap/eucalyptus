//! `light_bake` (LGT-35): [`ProjectBaker`], the [`LightBaker`] `euc_engine_mcp` gives
//! `euc_lighting`'s `light_*` surface. It runs [`cook_light_bake_at`], the bake
//! `eucalyptus-cook light bake` runs, on a cooked world in the project through the project's
//! cook cache, so the tool and the command write the same bytes.
//!
//! Every path is relative to the project root and stays inside it. The bake runs to the end
//! before the tool returns: the engine server has no job queue or cook farm to hand it to yet.

use std::path::{Component, Path, PathBuf};

use euc_agent_surface::{Args, ToolError};
use euc_lighting::LightBaker;
use serde_json::{json, Value};

use crate::command::{cook_light_bake_at, parse_cell, BakePayloads, BakeQuality};

/// Bakes cooked worlds of the project at `root`, with its content at `root/content`.
pub struct ProjectBaker {
    root: PathBuf,
}

impl ProjectBaker {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
        }
    }

    /// `relative` under the project root, refused when it climbs out of it.
    fn path(&self, relative: &str, pointer: &str) -> Result<PathBuf, ToolError> {
        let path = Path::new(relative);
        if !path
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
        {
            return Err(ToolError::invalid(
                pointer,
                "use a path relative to the project root, without `..`",
            ));
        }
        Ok(self.root.join(path))
    }
}

impl LightBaker for ProjectBaker {
    fn bake(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let world = self.path(args.required_str("world")?, "/world")?;
        let bake = self.path(args.required_str("bake")?, "/bake")?;
        if !world.is_dir() {
            return Err(ToolError::not_found(
                format!("cooked world `{}`", args.required_str("world")?),
                "Name a folder that holds <world>.manifest and its payloads, as `eucalyptus-cook world hlod --out` writes it.",
            ));
        }
        if !bake.is_file() {
            return Err(ToolError::not_found(
                format!("bake file `{}`", args.required_str("bake")?),
                "Name the RON file with the time-of-day keys and materials eucalyptus-cook light bake reads.",
            ));
        }
        let out = args.str("out").map(|p| self.path(p, "/out")).transpose()?;
        let payloads = args
            .str("payloads")
            .map(|p| self.path(p, "/payloads"))
            .transpose()?;
        let payloads = match (&payloads, args.bool("list").unwrap_or(false)) {
            (Some(_), true) => {
                return Err(ToolError::invalid(
                    "/list",
                    "`list` writes the payloads into the world folder; leave `payloads` out",
                ))
            }
            (Some(dir), false) => BakePayloads::Folder(dir),
            (None, true) => BakePayloads::World,
            (None, false) => BakePayloads::None,
        };
        let quality = match args.str("quality") {
            None => BakeQuality::Project,
            Some(name) => BakeQuality::parse(name).ok_or_else(|| {
                ToolError::invalid("/quality", format!("unknown preset `{name}`"))
            })?,
        };
        let mut cells = Vec::new();
        if let Some(list) = args.get("cells").and_then(Value::as_array) {
            for (i, text) in list.iter().enumerate() {
                let text = text.as_str().unwrap_or_default();
                let cell = parse_cell(text).ok_or_else(|| {
                    ToolError::invalid(format!("/cells/{i}"), format!("`{text}` is not a cell"))
                })?;
                cells.push(cell);
            }
        }
        let report = cook_light_bake_at(
            &self.root,
            &self.root.join("content"),
            &world,
            &bake,
            &cells,
            out.as_deref(),
            payloads,
            quality,
        )
        .map_err(ToolError::failed)?;
        let (mut steps, mut hits) = (0, 0);
        let cells: Vec<Value> = report
            .cells
            .iter()
            .map(|cell| {
                steps += cell.steps();
                hits += cell.cache_hits();
                let id = cell.cell;
                json!({
                    "cell": format!("{}/{}/{}/{}", id.level(), id.x(), id.y(), id.slab()),
                    "probe_volumes": cell.probes.len(),
                    "lightmaps": cell.lightmaps.len(),
                    "captures": cell.captures.len(),
                    "steps": cell.steps(),
                    "cache_hits": cell.cache_hits(),
                    "mismatches": cell.mismatches(),
                })
            })
            .collect();
        let interiors: Vec<Value> = report
            .interiors
            .iter()
            .map(|room| {
                steps += room.steps();
                hits += room.cache_hits();
                json!({
                    "interior": room.interior.0,
                    "probe_volumes": room.probes.len(),
                    "lightmaps": room.lightmaps.len(),
                    "steps": room.steps(),
                    "cache_hits": room.cache_hits(),
                    "mismatches": room.mismatches(),
                })
            })
            .collect();
        let mut out = json!({
            "quality": quality.as_str(),
            "cells": cells,
            "steps": steps,
            "cache_hits": hits,
        });
        if !interiors.is_empty() {
            out["interiors"] = Value::Array(interiors);
        }
        if let Some(done) = report.listed {
            out["listed"] = json!(done.listed);
            out["removed"] = json!(done.removed);
        }
        Ok(out)
    }
}
