//! Direct3D 12's compiled shaders, kept on disk between runs (RHI-54,
//! `rhi.dx12_shader_cache`). Windows only, off by default.
//!
//! `wgpu` has a driver cache on Vulkan only, so on Direct3D 12 every start compiles every shader
//! from its text with `D3DCompile`, the slow part by far. This keeps that compiler's output:
//!
//! - The first run makes a pipeline the ordinary way, with all of `wgpu`'s checks. Once it is
//!   ready its shaders are queued, and later, one a frame while nothing else is compiling, the
//!   pipelines' own thread compiles the same text again and keeps the code
//!   ([`ShaderCache::accept`], [`ShaderCache::store_next`]).
//! - A later run that asks for the same pipeline writes the text again ([`hlsl`]), finds the code
//!   under it and hands that to `wgpu` ([`ShaderCache::take`]). Direct3D still checks the code
//!   and its registers when it makes the pipeline; if that fails, the pipeline is made the
//!   ordinary way at once.
//!
//! A pipeline is known by [`pipeline_hash`]: its whole description, its layouts, its WGSL and
//! everything the device was made with, because `wgpu` checks none of that for code it did not
//! compile. Such a pipeline also has no draw-time check that a bound buffer is large enough or
//! that every push constant was set, so a debug build and `rhi.api_validation` never use it.
//! With `dxcompiler.dll` beside the program, and for binding arrays, nothing is kept.

#[cfg(any(windows, all(test, not(target_family = "wasm")), feature = "fuzzing"))]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod file;
#[cfg(any(windows, all(test, not(target_family = "wasm"))))]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod hlsl;

#[cfg(windows)]
mod compiler;
#[cfg(all(test, not(target_family = "wasm")))]
mod tests;

use std::path::PathBuf;
use std::sync::Arc;

use crate::binding::BindGroupLayoutDesc;
use crate::pipeline::{ContentHash, PipelineDesc};

/// What a device was asked for, once it is known to compile with `D3DCompile`.
pub(crate) struct Ask {
    pub path: PathBuf,
    /// The instance's `DEBUG` flag.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub debug: bool,
    #[cfg_attr(not(windows), allow(dead_code))]
    pub downlevel: wgpu::DownlevelFlags,
    /// Closing the device waits until every waiting pipeline's shaders are kept.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub all: bool,
    /// Drop the file when the last device that used it never drew.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub marker: bool,
}

/// A pipeline's description with everything it refers to by handle or hash.
#[derive(Clone)]
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) struct Whole {
    pub desc: PipelineDesc,
    pub layouts: Vec<BindGroupLayoutDesc>,
    /// WGSL by its hash, one for each stage.
    pub sources: Vec<(ContentHash, Arc<[u8]>)>,
}

/// A stage made from kept code.
pub(crate) struct Stage {
    pub module: wgpu::ShaderModule,
    pub entry: String,
}

/// How often kept shaders were used, for tests and the log.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Dx12ShaderCacheStats {
    /// Pipelines made from kept shaders this run.
    pub hits: u64,
    /// Pipelines whose shaders were compiled and kept this run.
    pub stored: u64,
    /// Kept shaders Direct3D refused; the pipeline was then made the ordinary way.
    pub refused: u64,
}

/// What a pipeline is known by. `context` covers the compiler, `wgpu` and the device.
#[cfg(any(windows, all(test, not(target_family = "wasm"))))]
fn pipeline_hash(context: &file::Hash, whole: &Whole) -> file::Hash {
    let mut desc = whole.desc.clone();
    // A label changes nothing, and a layout's handle is only this run's number for it.
    match &mut desc {
        PipelineDesc::Graphics(desc) => {
            desc.label.clear();
            desc.layouts.clear();
        }
        PipelineDesc::Compute(desc) => {
            desc.label.clear();
            desc.layouts.clear();
        }
    }
    let mut hasher = blake3::Hasher::new();
    let mut part = |bytes: &[u8]| {
        hasher.update(&(bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    };
    part(context);
    // `Debug` prints every field, one added later too.
    part(format!("{desc:?}").as_bytes());
    part(format!("{:?}", whole.layouts).as_bytes());
    for (_, wgsl) in &whole.sources {
        part(wgsl);
    }
    *hasher.finalize().as_bytes()
}

/// Every stage's text, vertex then fragment, or compute. `None` for what [`hlsl`] does not cover.
#[cfg(any(windows, all(test, not(target_family = "wasm"))))]
fn texts(whole: &Whole, abilities: &hlsl::Abilities) -> Option<Vec<hlsl::StageText>> {
    use naga::ShaderStage;
    let push = whole.desc.push_constant_bytes();
    let options = hlsl::options(&whole.layouts, push, &abilities.limits)?;
    let parse = |index: usize, stage: ShaderStage, entry: &str| {
        let wgsl = std::str::from_utf8(&whole.sources.get(index)?.1).ok()?;
        hlsl::Module::parse(wgsl, stage, entry, abilities)
    };
    match &whole.desc {
        PipelineDesc::Compute(desc) => {
            let module = parse(0, ShaderStage::Compute, &desc.shader.entry)?;
            Some(vec![module.text(&options, None, false)?])
        }
        PipelineDesc::Graphics(desc) => {
            let multisampled = desc.samples > 1;
            let vertex = parse(0, ShaderStage::Vertex, &desc.vertex.entry)?;
            let fragment = match &desc.fragment {
                Some(stage) => Some(parse(1, ShaderStage::Fragment, &stage.entry)?),
                None => None,
            };
            let mut texts = vec![vertex.text(&options, fragment.as_ref(), multisampled)?];
            if let Some(fragment) = &fragment {
                texts.push(fragment.text(&options, None, multisampled)?);
            }
            Some(texts)
        }
    }
}

/// What a shader's code is kept under: its whole text, its entry point and target.
#[cfg(windows)]
fn shader_key(context: &file::Hash, text: &hlsl::StageText) -> file::Hash {
    let mut hasher = blake3::Hasher::new();
    hasher.update(context);
    for part in [text.profile, &text.entry, &text.source] {
        hasher.update(&(part.len() as u64).to_le_bytes());
        hasher.update(part.as_bytes());
    }
    *hasher.finalize().as_bytes()
}

#[cfg(windows)]
pub(crate) use on_windows::ShaderCache;

#[cfg(windows)]
mod on_windows {
    use std::collections::{HashSet, VecDeque};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
    use std::sync::{Mutex, MutexGuard, PoisonError};

    use super::compiler::{self, Compiler};
    use super::file::{self, Contents, Hash, Shader};
    use super::hlsl::{self, Abilities};
    use super::{pipeline_hash, shader_key, texts, Ask, Dx12ShaderCacheStats, Stage, Whole};

    /// The most pipelines waiting to be kept. More than a game's loading makes.
    const MAX_WAITING: usize = 4096;

    pub(crate) struct ShaderCache {
        path: PathBuf,
        context: Hash,
        compiler: Compiler,
        abilities: Abilities,
        contents: Mutex<Contents>,
        /// Pipelines `wgpu` made this run whose shaders are still to be kept.
        waiting: Mutex<VecDeque<Whole>>,
        waiting_len: AtomicUsize,
        /// Pipelines Direct3D refused this run, not to be kept again.
        refused: Mutex<HashSet<Hash>>,
        /// Something the file does not have.
        dirty: AtomicBool,
        /// Set while a launch that uses the file has not drawn; see `pso_disk::marker_path`.
        marker: Mutex<Option<PathBuf>>,
        hits: AtomicU64,
        stored: AtomicU64,
        refusals: AtomicU64,
        all: bool,
    }

    fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
        mutex.lock().unwrap_or_else(PoisonError::into_inner)
    }

    impl ShaderCache {
        /// The cache in `ask`'s file, and why that file was dropped, if it was. `None` when the
        /// compiler `wgpu` loaded cannot be found.
        pub(crate) fn open(device: &wgpu::Device, mut ask: Ask) -> (Option<Self>, Option<String>) {
            let Some(compiler) = Compiler::loaded(ask.debug) else {
                return (None, Some("the shader compiler was not found".into()));
            };
            let abilities = Abilities {
                features: device.features(),
                downlevel: ask.downlevel,
                limits: device.limits(),
            };
            let context = file::hash(
                format!("{:?}\0{}", compiler.describe(), hlsl::describe(&abilities)).as_bytes(),
            );
            if ask.all {
                // Tests make devices of several kinds one after another: a file for each.
                let kind = u32::from_le_bytes([context[0], context[1], context[2], context[3]]);
                ask.path.set_extension(format!("{kind:08x}.dxbc"));
            }
            let marker = crate::pso_disk::marker_path(&ask.path);
            let mut dropped = None;
            let mut contents = if ask.marker && marker.exists() {
                // The last launch that used this file never drew.
                let _ = std::fs::remove_file(&ask.path);
                dropped = Some("the last start that used it did not draw".to_string());
                None
            } else {
                file::load(&ask.path, &context).unwrap_or_else(|why| {
                    dropped = Some(why);
                    None
                })
            };
            // As with the driver's blob: no marker, no use of the file.
            if ask.marker && contents.is_some() && crate::pso_disk::store(&marker, b"").is_err() {
                contents = None;
            }
            if contents.is_none() {
                let _ = std::fs::remove_file(&marker);
            }
            let cache = Self {
                marker: Mutex::new((ask.marker && contents.is_some()).then_some(marker)),
                path: ask.path,
                context,
                compiler,
                abilities,
                dirty: AtomicBool::new(false),
                contents: Mutex::new(contents.unwrap_or_default()),
                waiting: Mutex::default(),
                waiting_len: AtomicUsize::new(0),
                refused: Mutex::default(),
                hits: AtomicU64::new(0),
                stored: AtomicU64::new(0),
                refusals: AtomicU64::new(0),
                all: ask.all,
            };
            (Some(cache), dropped)
        }

        /// The stages of a pipeline `wgpu` made on an earlier run, from the code kept then.
        pub(crate) fn take(&self, device: &wgpu::Device, whole: &Whole) -> Option<Vec<Stage>> {
            let hash = pipeline_hash(&self.context, whole);
            let kept = lock(&self.contents).pipelines.get(&hash)?.clone();
            let texts = texts(whole, &self.abilities)?;
            let keys: Vec<Hash> = texts.iter().map(|t| shader_key(&self.context, t)).collect();
            if keys != kept {
                return None;
            }
            let mut codes = Vec::with_capacity(keys.len());
            {
                let mut contents = lock(&self.contents);
                for key in &keys {
                    let shader = contents.shaders.get_mut(key)?;
                    shader.used = true;
                    codes.push(shader.code.clone());
                }
            }
            let stages = texts.into_iter().zip(codes).map(|(text, code)| Stage {
                module: compiler::module(device, &text, &code),
                entry: text.entry,
            });
            Some(stages.collect())
        }

        /// A pipeline [`Self::take`] gave the stages of was made.
        pub(crate) fn hit(&self) {
            self.hits.fetch_add(1, Ordering::Relaxed);
        }

        /// Direct3D refused what [`Self::take`] gave: it is dropped and not kept again this run.
        pub(crate) fn refuse(&self, whole: &Whole) {
            let hash = pipeline_hash(&self.context, whole);
            let mut contents = lock(&self.contents);
            if let Some(stages) = contents.pipelines.remove(&hash) {
                for stage in stages {
                    contents.shaders.remove(&stage);
                }
                let Contents { shaders, pipelines } = &mut *contents;
                pipelines.retain(|_, stages| stages.iter().all(|key| shaders.contains_key(key)));
            }
            lock(&self.refused).insert(hash);
            self.refusals.fetch_add(1, Ordering::Relaxed);
            self.dirty.store(true, Ordering::Relaxed);
        }

        /// `wgpu` checked and made this pipeline: its shaders are to be kept.
        pub(crate) fn accept(&self, whole: Whole) {
            let mut waiting = lock(&self.waiting);
            if waiting.len() < MAX_WAITING {
                waiting.push_back(whole);
                self.waiting_len.store(waiting.len(), Ordering::Relaxed);
            }
        }

        /// Whether [`Self::store_next`] has work.
        pub(crate) fn is_waiting(&self) -> bool {
            self.waiting_len.load(Ordering::Relaxed) != 0
        }

        /// Compiles and keeps one waiting pipeline's shaders. `false` when none waits.
        pub(crate) fn store_next(&self) -> bool {
            let whole = {
                let mut waiting = lock(&self.waiting);
                let whole = waiting.pop_front();
                self.waiting_len.store(waiting.len(), Ordering::Relaxed);
                whole
            };
            let Some(whole) = whole else {
                return false;
            };
            let hash = pipeline_hash(&self.context, &whole);
            if lock(&self.refused).contains(&hash)
                || lock(&self.contents).pipelines.contains_key(&hash)
            {
                return true;
            }
            let Some(texts) = texts(&whole, &self.abilities) else {
                return true;
            };
            let mut keys = Vec::with_capacity(texts.len());
            for text in &texts {
                let key = shader_key(&self.context, text);
                if !lock(&self.contents).shaders.contains_key(&key) {
                    let Some(code) = self.compiler.compile(text) else {
                        return true;
                    };
                    if !file::is_container(&code) {
                        return true;
                    }
                    let shader = Shader {
                        code: code.into(),
                        used: true,
                    };
                    lock(&self.contents).shaders.insert(key, shader);
                }
                keys.push(key);
            }
            let mut contents = lock(&self.contents);
            for key in &keys {
                if let Some(shader) = contents.shaders.get_mut(key) {
                    shader.used = true;
                }
            }
            contents.pipelines.insert(hash, keys);
            contents.trim(file::MAX_BYTES);
            drop(contents);
            self.stored.fetch_add(1, Ordering::Relaxed);
            self.dirty.store(true, Ordering::Relaxed);
            true
        }

        /// The device closes: writes what is new.
        pub(crate) fn close(&self) {
            if self.all {
                while self.store_next() {}
                eprintln!("euc_rhi kept shaders: {:?}", self.stats());
            }
            // Nothing can report a failure now.
            let _ = self.save();
        }

        /// Writes the file if there is something new.
        pub(crate) fn save(&self) -> Result<(), String> {
            if !self.dirty.swap(false, Ordering::Relaxed) {
                return Ok(());
            }
            let bytes = lock(&self.contents).encode(&self.context);
            crate::pso_disk::store(&self.path, &bytes).inspect_err(|_| {
                self.dirty.store(true, Ordering::Relaxed);
            })
        }

        /// A frame drew, or the device closed cleanly: the file is good.
        pub(crate) fn clear_marker(&self) {
            if let Some(marker) = lock(&self.marker).take() {
                let _ = std::fs::remove_file(marker);
            }
        }

        pub(crate) fn stats(&self) -> Dx12ShaderCacheStats {
            Dx12ShaderCacheStats {
                hits: self.hits.load(Ordering::Relaxed),
                stored: self.stored.load(Ordering::Relaxed),
                refused: self.refusals.load(Ordering::Relaxed),
            }
        }
    }
}

/// Elsewhere there is no `D3DCompile`, and no value of this type.
#[cfg(not(windows))]
pub(crate) enum ShaderCache {}

#[cfg(not(windows))]
impl ShaderCache {
    pub(crate) fn open(_: &wgpu::Device, _: Ask) -> (Option<Self>, Option<String>) {
        (None, None)
    }

    pub(crate) fn take(&self, _: &wgpu::Device, _: &Whole) -> Option<Vec<Stage>> {
        match *self {}
    }

    pub(crate) fn hit(&self) {
        match *self {}
    }

    pub(crate) fn refuse(&self, _: &Whole) {
        match *self {}
    }

    pub(crate) fn accept(&self, _: Whole) {
        match *self {}
    }

    pub(crate) fn is_waiting(&self) -> bool {
        match *self {}
    }

    pub(crate) fn store_next(&self) -> bool {
        match *self {}
    }

    pub(crate) fn save(&self) -> Result<(), String> {
        match *self {}
    }

    pub(crate) fn close(&self) {
        match *self {}
    }

    pub(crate) fn clear_marker(&self) {
        match *self {}
    }

    pub(crate) fn stats(&self) -> Dx12ShaderCacheStats {
        match *self {}
    }
}
