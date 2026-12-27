//! `D3DCompile`, from the `d3dcompiler_47.dll` that `wgpu` has loaded (RHI-54).
#![allow(unsafe_code)]

use std::ffi::{c_void, CString};
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;

use windows::core::{s, w, HRESULT, PCSTR};
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::Graphics::Direct3D::Fxc::{
    D3DCOMPILE_DEBUG, D3DCOMPILE_ENABLE_STRICTNESS, D3DCOMPILE_SKIP_OPTIMIZATION,
};
use windows::Win32::Graphics::Direct3D::{ID3DBlob, D3D_SHADER_MACRO};
use windows::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetModuleHandleExW, GetProcAddress,
};

use super::file::{hash, Hash};
use super::hlsl::StageText;

/// `D3DCompile`'s signature, from `d3dcompiler.h`.
type D3dCompile = unsafe extern "system" fn(
    *const c_void,
    usize,
    PCSTR,
    *const D3D_SHADER_MACRO,
    *mut c_void,
    PCSTR,
    PCSTR,
    u32,
    u32,
    *mut Option<ID3DBlob>,
    *mut Option<ID3DBlob>,
) -> HRESULT;

pub(crate) struct Compiler {
    /// Held so the library stays loaded while `compile` may be called.
    module: HMODULE,
    compile: D3dCompile,
    flags: u32,
    file_hash: Hash,
}

// SAFETY: `module` is a counted reference to a loaded library, which any thread may use and
// release, and `D3DCompile` may be called from several threads at once.
unsafe impl Send for Compiler {}
// SAFETY: as above; nothing here changes after it is made.
unsafe impl Sync for Compiler {}

impl Compiler {
    /// The compiler `wgpu` uses, once its Direct3D 12 instance is made. `debug` is the instance's
    /// `DEBUG` flag, under which `wgpu` compiles without optimising.
    pub(crate) fn loaded(debug: bool) -> Option<Self> {
        let mut module = HMODULE::default();
        // SAFETY: the name is a constant string and `module` outlives the call. Without flags the
        // call finds a library that is already loaded and adds a reference to it.
        unsafe { GetModuleHandleExW(0, w!("d3dcompiler_47.dll"), &mut module) }.ok()?;
        // SAFETY: `module` was just given, and is held until `drop`.
        let found = unsafe { GetProcAddress(module, s!("D3DCompile")) };
        let mut flags = D3DCOMPILE_ENABLE_STRICTNESS;
        if debug {
            flags |= D3DCOMPILE_DEBUG | D3DCOMPILE_SKIP_OPTIMIZATION;
        }
        let made = found.zip(file_of(module)).and_then(|(found, path)| {
            Some(Self {
                module,
                // SAFETY: `D3DCompile` in this library has the signature `d3dcompiler.h` gives,
                // which `D3dCompile` repeats, `Option<ID3DBlob>` being a nullable pointer.
                compile: unsafe {
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, D3dCompile>(found)
                },
                flags,
                file_hash: hash(&std::fs::read(path).ok()?),
            })
        });
        if made.is_none() {
            // SAFETY: gives back the reference taken above; nothing uses `module` after it.
            let _ = unsafe { FreeLibrary(module) };
        }
        made
    }

    /// The library's contents and the flags: a shader compiled by another is not used.
    pub(crate) fn describe(&self) -> (Hash, u32) {
        (self.file_hash, self.flags)
    }

    /// The compiled code, or `None` when it does not compile.
    pub(crate) fn compile(&self, text: &StageText) -> Option<Vec<u8>> {
        let entry = CString::new(text.entry.as_str()).ok()?;
        let profile = CString::new(text.profile).ok()?;
        let (mut code, mut errors) = (None, None);
        // SAFETY: the source is `len` readable bytes and the two names end in NUL; all three
        // outlive the call. A null source name, macro list and include handler are allowed. The
        // two outputs are null pointers the call may set to a blob whose reference passes to us.
        let result = unsafe {
            (self.compile)(
                text.source.as_ptr().cast(),
                text.source.len(),
                PCSTR::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
                PCSTR(entry.as_ptr().cast()),
                PCSTR(profile.as_ptr().cast()),
                self.flags,
                0,
                &mut code,
                &mut errors,
            )
        };
        let code = code.filter(|_| result.is_ok())?;
        // SAFETY: a blob's pointer is readable for its size while the blob lives, and the bytes
        // are copied out before `code` is released. An empty blob may give a null pointer.
        unsafe {
            let (start, len) = (code.GetBufferPointer(), code.GetBufferSize());
            (!start.is_null()).then(|| std::slice::from_raw_parts(start.cast::<u8>(), len).to_vec())
        }
    }
}

impl Drop for Compiler {
    fn drop(&mut self) {
        // SAFETY: gives back the reference `loaded` took; `compile` cannot be called after this.
        let _ = unsafe { FreeLibrary(self.module) };
    }
}

/// The file a loaded library came from.
fn file_of(module: HMODULE) -> Option<PathBuf> {
    let mut path = vec![0u16; 32_768];
    // SAFETY: `module` is loaded, and the call writes at most the slice's length.
    let len = unsafe { GetModuleFileNameW(Some(module), &mut path) } as usize;
    if len == 0 || len >= path.len() {
        return None;
    }
    Some(std::ffi::OsString::from_wide(&path[..len]).into())
}

/// A module of `code`, which `wgpu` hands to the driver as it is.
///
/// Its caller, [`super::ShaderCache::take`], gives only code that [`Compiler::compile`] made on
/// this machine from the text `wgpu` itself compiles for the same stage of the same pipeline,
/// which `wgpu` had then checked and made, on a device with the same abilities.
pub(crate) fn module(device: &wgpu::Device, text: &StageText, code: &[u8]) -> wgpu::ShaderModule {
    let entry = wgpu::PassthroughShaderEntryPoint {
        name: text.entry.as_str().into(),
        // Read on Metal only.
        workgroup_size: (0, 0, 0),
    };
    let desc = wgpu::ShaderModuleDescriptorPassthrough {
        label: None,
        entry_points: std::slice::from_ref(&entry).into(),
        spirv: None,
        dxil: Some(code.into()),
        hlsl: None,
        metallib: None,
        msl: None,
        glsl: None,
        wgsl: None,
    };
    // SAFETY: `create_shader_module_passthrough` asks that the code is valid and fits how it is
    // used. It was read from this machine's own cache file after the file's checksum, its context
    // (the compiler's file and flags, `wgpu`'s version, the device's features and limits), the
    // code's own hash and its `DXBC` header matched, and it is looked up by the whole text it was
    // compiled from, for a pipeline whose full description `wgpu` accepted before. The text has
    // `wgpu`'s bounds checks, loop bounds and zeroed workgroup memory in it, and Direct3D checks
    // the code's own digest and its registers against the root signature when the pipeline is
    // made. Not covered: someone deliberately rewriting the user's own cache folder, as with the
    // driver's pipeline cache (`pso_disk::driver_cache`).
    unsafe { device.create_shader_module_passthrough(desc) }
}
