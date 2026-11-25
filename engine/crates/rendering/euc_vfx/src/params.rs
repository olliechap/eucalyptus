//! Spawn parameters (VFX-18): values for an effect's user parameters, given per spawn, per
//! `Emitter` and on a running instance.
//!
//! An instance whose values all equal the defaults uses its effect's parameter-block rows, CPU
//! spawn schedule and user block, so effects that never set a value cost nothing. An instance
//! with a value gets, per emitter, a row of its own lowered with its values (which also carries
//! its spawn schedule), and one user-block entry its fused kernel reads. Rows and entries are
//! pooled. Values apply at the fixed-step boundary: [`VfxWorld::plan_step`] rewrites the rows
//! and entry of each instance changed since the last step, in their existing storage.

use euc_vfx_graph::{
    CompiledEmitter, ModuleRegistry, ParamId, ParamType, ParamValue, VfxGraph, VfxParamValue,
    MAX_USER_PARAMS,
};

use crate::world::{VfxInstanceId, VfxSystemId, VfxWorld};
use crate::VfxError;

/// Most values one spawn or `Emitter` carries.
pub const MAX_SPAWN_PARAMS: usize = 8;

/// Values for an effect's user parameters, held inline: no allocation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VfxParams {
    len: u8,
    /// A value was set past [`MAX_SPAWN_PARAMS`]; spawning refuses it (`TooManyParams`).
    overflow: bool,
    items: [(ParamId, VfxParamValue); MAX_SPAWN_PARAMS],
}

impl Default for VfxParams {
    fn default() -> Self {
        Self {
            len: 0,
            overflow: false,
            items: [(ParamId(0), VfxParamValue::Float(0.0)); MAX_SPAWN_PARAMS],
        }
    }
}

impl VfxParams {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets or replaces a value. `TooManyParams` past [`MAX_SPAWN_PARAMS`].
    pub fn set(&mut self, id: ParamId, value: VfxParamValue) -> Result<(), VfxError> {
        let len = self.len as usize;
        if let Some(item) = self.items[..len].iter_mut().find(|(p, _)| *p == id) {
            item.1 = value;
            return Ok(());
        }
        if len == MAX_SPAWN_PARAMS {
            return Err(VfxError::TooManyParams);
        }
        self.items[len] = (id, value);
        self.len += 1;
        Ok(())
    }

    /// Builder form of [`VfxParams::set`]; an overflow is kept and refused when spawned
    /// (`TooManyParams`).
    pub fn with(mut self, id: ParamId, value: VfxParamValue) -> Self {
        if self.set(id, value).is_err() {
            self.overflow = true;
        }
        self
    }

    pub fn get(&self, id: ParamId) -> Option<VfxParamValue> {
        self.iter().find(|(p, _)| *p == id).map(|(_, v)| v)
    }

    pub fn iter(&self) -> impl Iterator<Item = (ParamId, VfxParamValue)> + '_ {
        self.items[..self.len as usize].iter().copied()
    }

    pub fn len(&self) -> usize {
        self.len as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0 && !self.overflow
    }

    pub(crate) fn overflowed(&self) -> bool {
        self.overflow
    }
}

/// One user parameter of a loaded effect.
#[derive(Clone, Debug, PartialEq)]
pub struct ParamInfo {
    pub name: String,
    pub id: ParamId,
    pub default: ParamValue,
    /// False for curves, choices, materials and parameters a module folds.
    pub settable: bool,
}

/// A loaded effect's user parameters, kept by [`VfxWorld::load_graph`].
#[derive(Clone, Debug)]
pub(crate) struct LoadedParams {
    pub(crate) graph: VfxGraph,
    pub(crate) params: Vec<LoadedParam>,
    /// The run-time parameters of the fused kernel, by user-block slot.
    pub(crate) slots: Vec<ParamId>,
}

#[derive(Clone, Debug)]
pub(crate) struct LoadedParam {
    pub(crate) info: ParamInfo,
    /// Why it cannot be set on a running instance, when it cannot.
    pub(crate) not_settable: Option<String>,
}

impl LoadedParams {
    fn find(&self, id: ParamId) -> Option<&LoadedParam> {
        self.params.iter().find(|p| p.info.id == id)
    }

    /// The default of the parameter in user-block slot `slot`, as the block stores it.
    pub(crate) fn slot_value(&self, slot: usize, values: &VfxParams) -> [f32; 4] {
        let id = self.slots[slot];
        values
            .get(id)
            .or_else(|| {
                self.find(id)
                    .and_then(|p| VfxParamValue::from_param(&p.info.default))
            })
            .map_or([0.0; 4], VfxParamValue::to_vec4)
    }

    /// Whether every given value equals its parameter's default.
    pub(crate) fn all_default(&self, values: &VfxParams) -> bool {
        values.iter().all(|(id, v)| {
            self.find(id)
                .is_some_and(|p| VfxParamValue::from_param(&p.info.default) == Some(v))
        })
    }
}

/// Builds an effect's parameter table from its graph and fused kernel's use of it.
pub(crate) fn loaded_params(
    graph: &VfxGraph,
    slots: &[String],
    folded: &[(String, String)],
) -> Result<LoadedParams, VfxError> {
    let mut params: Vec<LoadedParam> = Vec::with_capacity(graph.user_params.len());
    for decl in &graph.user_params {
        let id = ParamId::from_name(&decl.name);
        if let Some(other) = params.iter().find(|p| p.info.id == id) {
            return Err(VfxError::ParamIdCollision {
                first: other.info.name.clone(),
                second: decl.name.clone(),
            });
        }
        let not_settable = match decl.default.ty() {
            ParamType::Curve | ParamType::ColorCurve | ParamType::Choice | ParamType::Material => {
                Some(format!(
                    "a {:?} is fixed when the effect loads",
                    decl.default.ty()
                ))
            }
            _ if VfxParamValue::from_param(&decl.default).is_none() => {
                Some("its default does not fit a settable value".to_string())
            }
            _ => folded
                .iter()
                .find(|(param, _)| *param == decl.name)
                .map(|(_, module)| format!("{module} folds it into the effect's kernel")),
        };
        params.push(LoadedParam {
            info: ParamInfo {
                name: decl.name.clone(),
                id,
                default: decl.default.clone(),
                settable: not_settable.is_none(),
            },
            not_settable,
        });
    }
    if slots.len() > MAX_USER_PARAMS {
        return Err(VfxError::TooManyUserParams {
            found: slots.len(),
            max: MAX_USER_PARAMS,
        });
    }
    let slots = slots.iter().map(|name| ParamId::from_name(name)).collect();
    Ok(LoadedParams {
        graph: graph.clone(),
        params,
        slots,
    })
}

/// A row of the parameter-block table.
#[derive(Clone, Debug)]
pub(crate) enum Row {
    /// Emitter `k` of a loaded effect.
    System(u32, u32),
    /// One emitter of one instance, lowered with its values.
    Instance(Box<CompiledEmitter>),
    /// Pooled; reused by the next instance that needs a row.
    Free,
}

impl VfxWorld {
    /// Checks `values` against effect `system`: each names a settable parameter, with its type
    /// and a finite value.
    pub(crate) fn check_params(
        &self,
        system: VfxSystemId,
        values: &VfxParams,
    ) -> Result<(), VfxError> {
        if values.overflowed() {
            return Err(VfxError::TooManyParams);
        }
        if values.is_empty() {
            return Ok(());
        }
        for (id, value) in values.iter() {
            self.check_param(system, id, value)?;
        }
        Ok(())
    }

    pub(crate) fn check_param(
        &self,
        system: VfxSystemId,
        id: ParamId,
        value: VfxParamValue,
    ) -> Result<(), VfxError> {
        let unknown = || VfxError::UnknownParam { system, param: id };
        let loaded = self.loaded_params(system).ok_or_else(unknown)?;
        let param = loaded.find(id).ok_or_else(unknown)?;
        if let Some(reason) = &param.not_settable {
            return Err(VfxError::ParamNotSettable {
                param: id,
                reason: format!("{}: {reason}", param.info.name),
            });
        }
        let expected = param.info.default.ty();
        if value.ty() != expected {
            return Err(VfxError::ParamType {
                param: id,
                expected,
            });
        }
        if !value.is_finite() {
            return Err(VfxError::BadParamValue {
                param: id,
                reason: format!("{} is not finite", param.info.name),
            });
        }
        Ok(())
    }

    /// The user parameters of a loaded effect: empty for one loaded with [`VfxWorld::load`].
    pub fn params_of(&self, system: VfxSystemId) -> Vec<ParamInfo> {
        self.loaded_params(system)
            .map(|l| l.params.iter().map(|p| p.info.clone()).collect())
            .unwrap_or_default()
    }

    /// The values a running effect was given (set at spawn, by `set_param` or its `Emitter`),
    /// whether or not they have applied yet. Parameters left out are at their defaults.
    pub fn instance_params(&self, id: VfxInstanceId) -> Option<VfxParams> {
        let index = self.live_index(id)?;
        self.slots[index].live.as_ref().map(|i| i.values)
    }

    /// Sets a running effect's parameter, from the next fixed step.
    pub fn set_param(
        &mut self,
        id: VfxInstanceId,
        param: ParamId,
        value: VfxParamValue,
    ) -> Result<(), VfxError> {
        let index = self.live_index(id).ok_or(VfxError::UnknownInstance(id))?;
        let system = self.slots[index]
            .live
            .as_ref()
            .map(|i| i.system())
            .ok_or(VfxError::UnknownInstance(id))?;
        self.check_param(system, param, value)?;
        let instance = self.slots[index].live.as_mut().expect("live");
        instance.values.set(param, value)?;
        instance.values_dirty = true;
        Ok(())
    }

    /// Replaces a running effect's values (an `Emitter` whose parameters changed), from the
    /// next fixed step. Parameters left out return to their defaults.
    pub(crate) fn replace_params(
        &mut self,
        id: VfxInstanceId,
        values: VfxParams,
    ) -> Result<(), VfxError> {
        let index = self.live_index(id).ok_or(VfxError::UnknownInstance(id))?;
        let system = self.slots[index]
            .live
            .as_ref()
            .map(|i| i.system())
            .ok_or(VfxError::UnknownInstance(id))?;
        self.check_params(system, &values)?;
        let instance = self.slots[index].live.as_mut().expect("live");
        instance.values = values;
        instance.values_dirty = true;
        Ok(())
    }

    /// Counts a parameter error no caller can be told of, and logs it once per effect and
    /// parameter.
    pub(crate) fn param_event_error(&mut self, system: VfxSystemId, error: &VfxError) {
        self.param_errors += 1;
        let param = match error {
            VfxError::UnknownParam { param, .. }
            | VfxError::ParamType { param, .. }
            | VfxError::ParamNotSettable { param, .. }
            | VfxError::BadParamValue { param, .. } => param.0,
            _ => u32::MAX,
        };
        if self.param_logged.insert((system.0, param)) {
            tracing::warn!("vfx: effect {} spawned at its defaults: {error}", system.0);
        }
    }

    /// Parameter-block rows instances hold of their own.
    pub fn param_rows(&self) -> u32 {
        self.rows
            .iter()
            .filter(|r| matches!(r, Row::Instance(_)))
            .count() as u32
    }

    /// At the step boundary: rewrites the rows and user-block entry of every instance whose
    /// values changed since the last step. A value set that the effect's lowering refuses (a
    /// range the wrong way round) is counted in `param_errors` and the instance keeps its last
    /// values.
    pub(crate) fn apply_params(&mut self) {
        // Built only when an instance changed, so a step with no changes allocates nothing.
        let mut registry: Option<ModuleRegistry> = None;
        let mut at = None;
        while let Some(index) = self.next_live(at) {
            at = Some(index);
            let Some(instance) = self.slots[index].live.as_mut() else {
                continue;
            };
            if !instance.values_dirty {
                continue;
            }
            instance.values_dirty = false;
            let system = instance.system();
            let values = instance.values;
            let Some(loaded) = self.params.get(system.0 as usize).and_then(Option::as_ref) else {
                continue;
            };
            if loaded.all_default(&values) {
                self.release_own_params(index);
                continue;
            }
            let lowered = loaded
                .graph
                .lower_with(
                    registry.get_or_insert_with(ModuleRegistry::builtin),
                    |name| {
                        values
                            .get(ParamId::from_name(name))
                            .map(VfxParamValue::to_param)
                    },
                )
                .and_then(|system| Ok(system.compile()?));
            let compiled = match lowered {
                Ok(compiled) => compiled,
                Err(e) => {
                    self.param_errors += 1;
                    tracing::warn!(
                        "vfx: {} keeps its last parameter values: {e}",
                        loaded.graph.name
                    );
                    continue;
                }
            };
            let block: [[f32; 4]; MAX_USER_PARAMS] = std::array::from_fn(|slot| {
                if slot < loaded.slots.len() {
                    loaded.slot_value(slot, &values)
                } else {
                    [0.0; 4]
                }
            });
            for (k, emitter) in compiled.emitters.into_iter().enumerate() {
                let row = match self.slots[index].live.as_ref().and_then(|i| i.run_row(k)) {
                    Some(row) => row,
                    None => {
                        let row = self.alloc_row();
                        if let Some(instance) = self.slots[index].live.as_mut() {
                            instance.set_run_row(k, row);
                        }
                        row
                    }
                };
                match &mut self.rows[row as usize] {
                    Row::Instance(existing) => **existing = emitter,
                    slot => *slot = Row::Instance(Box::new(emitter)),
                }
                self.dirty_rows.push(row);
            }
            let entry = match self.slots[index].live.as_ref().and_then(|i| i.user_entry) {
                Some(entry) => entry,
                None => {
                    let entry = self.alloc_user_entry();
                    if let Some(instance) = self.slots[index].live.as_mut() {
                        instance.user_entry = Some(entry);
                    }
                    entry
                }
            };
            self.user[entry as usize] = block;
            self.dirty_user.push(entry);
        }
    }

    /// Before a frame's steps: gives each instance with values waiting its own rows and user
    /// entry, filled with its effect's defaults, so the GPU buffers hold every row a step will
    /// read. [`VfxWorld::apply_params`] writes the values at the step.
    pub(crate) fn reserve_params(&mut self) {
        let mut at = None;
        while let Some(index) = self.next_live(at) {
            at = Some(index);
            let Some(instance) = self.slots[index].live.as_ref() else {
                continue;
            };
            if !instance.values_dirty {
                continue;
            }
            let system = instance.system();
            let values = instance.values;
            let Some(loaded) = self.loaded_params(system) else {
                continue;
            };
            if loaded.all_default(&values) {
                continue;
            }
            let runs = instance.run_count();
            for k in 0..runs {
                if self.slots[index]
                    .live
                    .as_ref()
                    .and_then(|i| i.run_row(k))
                    .is_some()
                {
                    continue;
                }
                let row = self.alloc_row();
                let emitter = self.systems[system.0 as usize].emitters[k].clone();
                self.rows[row as usize] = Row::Instance(Box::new(emitter));
                self.dirty_rows.push(row);
                if let Some(instance) = self.slots[index].live.as_mut() {
                    instance.set_run_row(k, row);
                }
            }
            if self.slots[index]
                .live
                .as_ref()
                .is_some_and(|i| i.user_entry.is_none())
            {
                let entry = self.alloc_user_entry();
                self.user[entry as usize] = self.user[self.user_entry[system.0 as usize] as usize];
                self.dirty_user.push(entry);
                if let Some(instance) = self.slots[index].live.as_mut() {
                    instance.user_entry = Some(entry);
                }
            }
        }
    }

    fn alloc_row(&mut self) -> u32 {
        match self.free_rows.pop() {
            Some(row) => row,
            None => {
                self.rows.push(Row::Free);
                self.rows.len() as u32 - 1
            }
        }
    }

    fn alloc_user_entry(&mut self) -> u32 {
        match self.free_user.pop() {
            Some(entry) => entry,
            None => {
                self.user.push([[0.0; 4]; MAX_USER_PARAMS]);
                self.user.len() as u32 - 1
            }
        }
    }

    /// Returns instance `index`'s own rows and user entry to the pools: it reads its effect's.
    pub(crate) fn release_own_params(&mut self, index: usize) {
        let Some(instance) = self.slots[index].live.as_mut() else {
            return;
        };
        let entry = instance.user_entry.take();
        for k in 0..instance.run_count() {
            if let Some(row) = instance.take_run_row(k) {
                self.rows[row as usize] = Row::Free;
                self.free_rows.push(row);
            }
        }
        if let Some(entry) = entry {
            self.free_user.push(entry);
        }
    }
}
