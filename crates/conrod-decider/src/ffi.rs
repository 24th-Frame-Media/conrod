//! The slice of llama.cpp (`llama`, `mtmd`, `ggml` DLLs, release b12359) this crate
//! drives, bound at run time.
//!
//! The big parameter structs are never declared in full: the library fills them with its
//! own defaults and only fields at stable early offsets are overwritten (see the
//! `*_OFFSET` constants, taken from `llama.h` / `mtmd.h` at the pinned tag). The blobs
//! are over-sized so a newer library can never write past them.

use libloading::Library;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Once, OnceLock};

pub type LlamaToken = i32;
pub type LlamaPos = i32;
pub type Dev = *mut c_void;

pub const BLOB_SIZE: usize = 1024;

/// An over-sized, 8-aligned buffer standing in for a by-value C parameter struct.
#[repr(C, align(8))]
#[derive(Clone, Copy)]
pub struct Blob(pub [u8; BLOB_SIZE]);

impl Blob {
    fn check_bounds<T>(&self, offset: usize) -> Result<(), String> {
        let size = std::mem::size_of::<T>();
        match offset.checked_add(size) {
            Some(end) if end <= self.0.len() => Ok(()),
            _ => Err(format!(
                "libllama/libmtmd ABI mismatch: offset {offset} + {size} exceeds Blob size {}",
                self.0.len()
            )),
        }
    }

    /// Read a value of type `T` at `offset`, bounds-checked against `Blob`'s size.
    ///
    /// # Safety
    /// Every bit pattern of `size_of::<T>()` bytes at `offset` must be valid for `T`
    /// (for example primitive integers or raw pointers; never read a C `bool` as Rust `bool`).
    pub unsafe fn try_get<T: Copy>(&self, offset: usize) -> Result<T, String> {
        self.check_bounds::<T>(offset)?;
        Ok(std::ptr::read_unaligned(
            self.0.as_ptr().add(offset) as *const T
        ))
    }

    /// Write `value` at `offset`, bounds-checked against `Blob`'s size.
    pub fn try_set<T: Copy>(&mut self, offset: usize, value: T) -> Result<(), String> {
        self.check_bounds::<T>(offset)?;
        unsafe {
            std::ptr::write_unaligned(self.0.as_mut_ptr().add(offset) as *mut T, value);
        }
        Ok(())
    }

    pub fn get_u8(&self, offset: usize) -> Result<u8, String> {
        unsafe { self.try_get::<u8>(offset) }
    }

    pub fn get_u32(&self, offset: usize) -> Result<u32, String> {
        unsafe { self.try_get::<u32>(offset) }
    }

    pub fn get_i32(&self, offset: usize) -> Result<i32, String> {
        unsafe { self.try_get::<i32>(offset) }
    }

    pub fn get_ptr(&self, offset: usize) -> Result<*const c_void, String> {
        unsafe { self.try_get::<*const c_void>(offset) }
    }
}

// llama_model_params
pub const MODEL_DEVICES_OFFSET: usize = 0;
pub const MODEL_N_GPU_LAYERS_OFFSET: usize = 16;
// llama_context_params
pub const CTX_N_CTX: usize = 0;
pub const CTX_N_BATCH: usize = 4;
pub const CTX_N_UBATCH: usize = 8;
pub const CTX_N_SEQ_MAX: usize = 12;
pub const CTX_N_OUTPUTS_MAX: usize = 20;
pub const CTX_N_OUTPUTS_MAX_PER_SEQ: usize = 24;
pub const CTX_N_THREADS: usize = 28;
pub const CTX_N_THREADS_BATCH: usize = 32;
// mtmd_context_params
pub const MTMD_USE_GPU: usize = 0;
pub const MTMD_DEVICE: usize = 8;
pub const MTMD_N_THREADS: usize = 20;
// llama_model_quantize_params
pub const QUANT_NTHREAD: usize = 0;
pub const QUANT_FTYPE: usize = 4;
pub const QUANT_ALLOW_REQUANTIZE: usize = 16;
pub const FTYPE_Q4_K_M: i32 = 15;

fn abi_err(field: &str, detail: impl std::fmt::Display) -> String {
    format!("libllama/libmtmd ABI mismatch: {field} {detail}")
}

fn plausible_outputs_max(v: u32) -> bool {
    v <= 16_777_216 || v == u32::MAX || v == i32::MAX as u32
}

/// Sanity-check defaults from `llama_model_default_params` before writing offsets.
pub fn validate_model_params(params: &Blob) -> Result<(), String> {
    let devices = params.get_ptr(MODEL_DEVICES_OFFSET)?;
    if !devices.is_null() {
        return Err(abi_err(
            "llama_model_params.devices",
            format_args!("default is non-null ({devices:p})"),
        ));
    }
    let n_gpu_layers = params.get_i32(MODEL_N_GPU_LAYERS_OFFSET)?;
    if !(-1..=10_000).contains(&n_gpu_layers) && n_gpu_layers != i32::MAX {
        return Err(abi_err(
            "llama_model_params.n_gpu_layers",
            format_args!("default is implausible ({n_gpu_layers})"),
        ));
    }
    Ok(())
}

/// Sanity-check defaults from `llama_context_default_params` before writing offsets.
pub fn validate_context_params(params: &Blob) -> Result<(), String> {
    let n_ctx = params.get_u32(CTX_N_CTX)?;
    if n_ctx > 16_777_216 {
        return Err(abi_err(
            "llama_context_params.n_ctx",
            format_args!("default is implausible ({n_ctx})"),
        ));
    }
    let n_batch = params.get_u32(CTX_N_BATCH)?;
    if !(1..=1_048_576).contains(&n_batch) {
        return Err(abi_err(
            "llama_context_params.n_batch",
            format_args!("default is implausible ({n_batch})"),
        ));
    }
    let n_ubatch = params.get_u32(CTX_N_UBATCH)?;
    if !(1..=1_048_576).contains(&n_ubatch) || n_ubatch > n_batch {
        return Err(abi_err(
            "llama_context_params.n_ubatch",
            format_args!("default is implausible ({n_ubatch}, n_batch={n_batch})"),
        ));
    }
    let n_seq_max = params.get_u32(CTX_N_SEQ_MAX)?;
    if !(1..=65_536).contains(&n_seq_max) {
        return Err(abi_err(
            "llama_context_params.n_seq_max",
            format_args!("default is implausible ({n_seq_max})"),
        ));
    }
    let n_outputs_max = params.get_u32(CTX_N_OUTPUTS_MAX)?;
    if !plausible_outputs_max(n_outputs_max) {
        return Err(abi_err(
            "llama_context_params.n_outputs_max",
            format_args!("default is implausible ({n_outputs_max})"),
        ));
    }
    let n_outputs_max_per_seq = params.get_u32(CTX_N_OUTPUTS_MAX_PER_SEQ)?;
    if !plausible_outputs_max(n_outputs_max_per_seq) {
        return Err(abi_err(
            "llama_context_params.n_outputs_max_per_seq",
            format_args!("default is implausible ({n_outputs_max_per_seq})"),
        ));
    }
    let n_threads = params.get_i32(CTX_N_THREADS)?;
    if !(1..=1024).contains(&n_threads) {
        return Err(abi_err(
            "llama_context_params.n_threads",
            format_args!("default is implausible ({n_threads})"),
        ));
    }
    let n_threads_batch = params.get_i32(CTX_N_THREADS_BATCH)?;
    if !(1..=1024).contains(&n_threads_batch) {
        return Err(abi_err(
            "llama_context_params.n_threads_batch",
            format_args!("default is implausible ({n_threads_batch})"),
        ));
    }
    Ok(())
}

/// Sanity-check defaults from `mtmd_context_params_default` before writing offsets.
pub fn validate_mtmd_params(params: &Blob) -> Result<(), String> {
    let use_gpu = params.get_u8(MTMD_USE_GPU)?;
    if use_gpu > 1 {
        return Err(abi_err(
            "mtmd_context_params.use_gpu",
            format_args!("default is not a bool byte ({use_gpu:#x})"),
        ));
    }
    let device = params.get_ptr(MTMD_DEVICE)?;
    if !device.is_null() {
        return Err(abi_err(
            "mtmd_context_params.device",
            format_args!("default is non-null ({device:p})"),
        ));
    }
    let n_threads = params.get_i32(MTMD_N_THREADS)?;
    if !(1..=1024).contains(&n_threads) {
        return Err(abi_err(
            "mtmd_context_params.n_threads",
            format_args!("default is implausible ({n_threads})"),
        ));
    }
    Ok(())
}

/// Sanity-check `llama_model_quantize_default_params` defaults before writing offsets.
pub fn validate_quantize_params(params: &Blob) -> Result<(), String> {
    let nthread = params.get_i32(QUANT_NTHREAD)?;
    if !(-1..=1024).contains(&nthread) {
        return Err(abi_err(
            "llama_model_quantize_params.nthread",
            format_args!("default is implausible ({nthread})"),
        ));
    }
    let ftype = params.get_i32(QUANT_FTYPE)?;
    if !(0..=1024).contains(&ftype) {
        return Err(abi_err(
            "llama_model_quantize_params.ftype",
            format_args!("default is implausible ({ftype})"),
        ));
    }
    let allow_requantize = params.get_u8(QUANT_ALLOW_REQUANTIZE)?;
    if allow_requantize > 1 {
        return Err(abi_err(
            "llama_model_quantize_params.allow_requantize",
            format_args!("default is not a bool byte ({allow_requantize:#x})"),
        ));
    }
    Ok(())
}

#[repr(C)]
pub struct LlamaEmbd {
    pub data: *const f32,
    pub n_rows: usize,
    pub n_embd: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MtmdDecoderPos {
    pub t: u32,
    pub x: u32,
    pub y: u32,
    pub z: u32,
}

#[repr(C)]
pub struct MtmdInputText {
    pub text: *const c_char,
    pub text_len: usize,
    pub add_special: bool,
    pub parse_special: bool,
}

pub const CHUNK_TEXT: c_int = 0;
pub const CHUNK_IMAGE: c_int = 1;
pub const PROCESS_DECODE: c_int = 1;
pub const DEVICE_GPU: c_int = 1;

pub type LogCallback = unsafe extern "C" fn(level: c_int, text: *const c_char, user: *mut c_void);

macro_rules! libs_of {
    (llama, $l:ident, $m:ident, $g:ident, $b:ident) => {
        [&$l]
    };
    (mtmd, $l:ident, $m:ident, $g:ident, $b:ident) => {
        [&$m]
    };
    (ggml, $l:ident, $m:ident, $g:ident, $b:ident) => {
        [&$g, &$b]
    };
}

/// Find `name` in the first of `libs` that exports it.
unsafe fn sym<T: Copy>(libs: &[&Library], name: &str) -> Result<T, String> {
    let mut last = String::new();
    for lib in libs {
        match lib.get::<T>(format!("{name}\0").as_bytes()) {
            Ok(s) => return Ok(*s),
            Err(e) => last = e.to_string(),
        }
    }
    Err(format!("{name}: {last}"))
}

// Binds every listed symbol from the DLL it lives in.
macro_rules! bind_all {
    ($( $lib:ident . $name:ident : fn($($arg:ty),*) $(-> $ret:ty)? ;)*) => {
        #[allow(non_snake_case)]
        #[derive(Clone)]
        pub struct Api {
            $( pub $name: unsafe extern "C" fn($($arg),*) $(-> $ret)?, )*
            _libs: Arc<Vec<Library>>,
        }
        impl Api {
            fn bind(llama: Library, mtmd: Library, ggml: Library, base: Library) -> Result<Api, String> {
                unsafe {
                    $( let $name = sym::<unsafe extern "C" fn($($arg),*) $(-> $ret)?>(
                        &libs_of!($lib, llama, mtmd, ggml, base), stringify!($name))?; )*
                    Ok(Api { $( $name, )* _libs: Arc::new(vec![llama, mtmd, ggml, base]) })
                }
            }
        }
    };
}
bind_all! {
    ggml.ggml_backend_load_all_from_path: fn(*const c_char);
    ggml.ggml_backend_dev_count: fn() -> usize;
    ggml.ggml_backend_dev_get: fn(usize) -> Dev;
    ggml.ggml_backend_dev_name: fn(Dev) -> *const c_char;
    ggml.ggml_backend_dev_description: fn(Dev) -> *const c_char;
    ggml.ggml_backend_dev_memory: fn(Dev, *mut usize, *mut usize);
    ggml.ggml_backend_dev_type: fn(Dev) -> c_int;
    llama.llama_log_set: fn(Option<LogCallback>, *mut c_void);
    llama.llama_backend_init: fn();
    llama.llama_model_default_params: fn() -> Blob;
    llama.llama_context_default_params: fn() -> Blob;
    llama.llama_model_load_from_file: fn(*const c_char, Blob) -> *mut c_void;
    llama.llama_model_free: fn(*mut c_void);
    llama.llama_init_from_model: fn(*mut c_void, Blob) -> *mut c_void;
    llama.llama_free: fn(*mut c_void);
    llama.llama_model_get_vocab: fn(*const c_void) -> *const c_void;
    llama.llama_model_n_embd_inp: fn(*const c_void) -> i32;
    llama.llama_model_size: fn(*const c_void) -> u64;
    llama.llama_model_meta_count: fn(*const c_void) -> i32;
    llama.llama_model_meta_key_by_index: fn(*const c_void, i32, *mut c_char, usize) -> i32;
    llama.llama_model_meta_val_str_by_index: fn(*const c_void, i32, *mut c_char, usize) -> i32;
    llama.llama_vocab_n_tokens: fn(*const c_void) -> i32;
    llama.llama_tokenize: fn(*const c_void, *const c_char, i32, *mut LlamaToken, i32, bool, bool) -> i32;
    llama.llama_get_memory: fn(*const c_void) -> *mut c_void;
    llama.llama_memory_clear: fn(*mut c_void, bool);
    llama.llama_batch_ext_init: fn(*mut c_void) -> *mut c_void;
    llama.llama_batch_ext_free: fn(*mut c_void);
    llama.llama_batch_ext_clear: fn(*mut c_void);
    llama.llama_batch_ext_add_token: fn(*mut c_void, i32, LlamaToken) -> i32;
    llama.llama_batch_ext_add_embd: fn(*mut c_void, i32, LlamaEmbd) -> i32;
    llama.llama_batch_ext_set_pos: fn(*mut c_void, i32, *const LlamaPos) -> bool;
    llama.llama_batch_ext_set_output_logits: fn(*mut c_void, i32, bool) -> bool;
    llama.llama_process: fn(*mut c_void, c_int, *mut c_void) -> i32;
    llama.llama_synchronize: fn(*mut c_void);
    llama.llama_get_logits_ith: fn(*mut c_void, i32) -> *mut f32;
    llama.llama_model_quantize_default_params: fn() -> Blob;
    llama.llama_model_quantize: fn(*const c_char, *const c_char, *const Blob) -> u32;
    mtmd.mtmd_log_set: fn(Option<LogCallback>, *mut c_void);
    mtmd.mtmd_context_params_default: fn() -> Blob;
    mtmd.mtmd_init_from_file: fn(*const c_char, *const c_void, Blob) -> *mut c_void;
    mtmd.mtmd_free: fn(*mut c_void);
    mtmd.mtmd_default_marker: fn() -> *const c_char;
    mtmd.mtmd_decode_use_mrope: fn(*const c_void) -> bool;
    mtmd.mtmd_bitmap_init: fn(u32, u32, *const u8) -> *mut c_void;
    mtmd.mtmd_bitmap_free: fn(*mut c_void);
    mtmd.mtmd_input_chunks_init: fn() -> *mut c_void;
    mtmd.mtmd_input_chunks_size: fn(*const c_void) -> usize;
    mtmd.mtmd_input_chunks_get: fn(*const c_void, usize) -> *const c_void;
    mtmd.mtmd_input_chunks_free: fn(*mut c_void);
    mtmd.mtmd_input_chunk_get_type: fn(*const c_void) -> c_int;
    mtmd.mtmd_input_chunk_get_tokens_text: fn(*const c_void, *mut usize) -> *const LlamaToken;
    mtmd.mtmd_input_chunk_get_tokens_image: fn(*const c_void) -> *const c_void;
    mtmd.mtmd_input_chunk_get_n_tokens: fn(*const c_void) -> usize;
    mtmd.mtmd_input_chunk_get_n_pos: fn(*const c_void) -> LlamaPos;
    mtmd.mtmd_tokenize: fn(*const c_void, *mut c_void, *const MtmdInputText, *const *const c_void, usize) -> i32;
    mtmd.mtmd_encode_chunk: fn(*mut c_void, *const c_void) -> i32;
    mtmd.mtmd_get_output_embd: fn(*mut c_void) -> *mut f32;
    mtmd.mtmd_image_tokens_get_decoder_pos: fn(*const c_void, LlamaPos, usize) -> MtmdDecoderPos;
}

/// The DLLs every install needs, in dependency order.
#[cfg(windows)]
pub const RUNTIME_DLLS: [&str; 4] = ["ggml-base.dll", "ggml.dll", "llama.dll", "mtmd.dll"];
#[cfg(not(windows))]
pub const RUNTIME_DLLS: [&str; 4] = ["libggml-base.so", "libggml.so", "libllama.so", "libmtmd.so"];

impl Api {
    /// Load the runtime from `dir` and register its compute backends (Vulkan, CPU).
    pub fn load(dir: &Path) -> Result<Api, String> {
        static RUNTIME: OnceLock<(PathBuf, Api)> = OnceLock::new();
        static LOAD_LOCK: Mutex<()> = Mutex::new(());
        static BACKEND_INIT: Once = Once::new();

        let dir = dir
            .canonicalize()
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        let cached = |(loaded, api): &(PathBuf, Api)| {
            if *loaded == dir {
                Ok(api.clone())
            } else {
                Err(format!(
                    "Runtime already loaded from {}; restart Conrod to use {}",
                    loaded.display(),
                    dir.display()
                ))
            }
        };
        if let Some(runtime) = RUNTIME.get() {
            return cached(runtime);
        }
        let _guard = LOAD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(runtime) = RUNTIME.get() {
            return cached(runtime);
        }

        let open = |name: &str| -> Result<Library, String> {
            let path = dir.join(name);
            #[cfg(windows)]
            let lib = unsafe {
                // LOAD_WITH_ALTERED_SEARCH_PATH: sibling DLLs resolve from `dir`.
                libloading::os::windows::Library::load_with_flags(&path, 0x0000_0008)
                    .map(Library::from)
            };
            #[cfg(not(windows))]
            let lib = unsafe { Library::new(&path) };
            lib.map_err(|e| format!("{}: {e}", path.display()))
        };
        for dll in RUNTIME_DLLS {
            if !dir.join(dll).is_file() {
                return Err(format!("{} is missing from {}", dll, dir.display()));
            }
        }
        let base = open(RUNTIME_DLLS[0])?;
        let ggml = open(RUNTIME_DLLS[1])?;
        let llama = open(RUNTIME_DLLS[2])?;
        let mtmd = open(RUNTIME_DLLS[3])?;
        let api = Api::bind(llama, mtmd, ggml, base)?;
        let c = CString::new(dir.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
        BACKEND_INIT.call_once(|| unsafe {
            (api.llama_log_set)(Some(log_sink), std::ptr::null_mut());
            (api.mtmd_log_set)(Some(log_sink), std::ptr::null_mut());
            (api.llama_backend_init)();
            (api.ggml_backend_load_all_from_path)(c.as_ptr());
        });
        let _ = RUNTIME.set((dir, api.clone()));
        Ok(api)
    }

    pub fn string(&self, p: *const c_char) -> String {
        if p.is_null() {
            String::new()
        } else {
            unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
        }
    }
}

/// llama.cpp's log, kept quiet unless `CONROD_DECIDER_LOG` is set.
unsafe extern "C" fn log_sink(_level: c_int, text: *const c_char, _user: *mut c_void) {
    if text.is_null() || std::env::var_os("CONROD_DECIDER_LOG").is_none() {
        return;
    }
    eprint!("{}", CStr::from_ptr(text).to_string_lossy());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_model_blob() -> Blob {
        let mut b = Blob([0u8; BLOB_SIZE]);
        let null = std::ptr::null::<c_void>();
        b.try_set(MODEL_DEVICES_OFFSET, null).unwrap();
        b.try_set(MODEL_N_GPU_LAYERS_OFFSET, 999i32).unwrap();
        b
    }

    fn valid_context_blob() -> Blob {
        let mut b = Blob([0u8; BLOB_SIZE]);
        b.try_set(CTX_N_CTX, 512u32).unwrap();
        b.try_set(CTX_N_BATCH, 2048u32).unwrap();
        b.try_set(CTX_N_UBATCH, 512u32).unwrap();
        b.try_set(CTX_N_SEQ_MAX, 1u32).unwrap();
        b.try_set(CTX_N_OUTPUTS_MAX, 0u32).unwrap();
        b.try_set(CTX_N_OUTPUTS_MAX_PER_SEQ, 0u32).unwrap();
        b.try_set(CTX_N_THREADS, 4i32).unwrap();
        b.try_set(CTX_N_THREADS_BATCH, 4i32).unwrap();
        b
    }

    fn valid_mtmd_blob() -> Blob {
        let mut b = Blob([0u8; BLOB_SIZE]);
        let null = std::ptr::null::<c_void>();
        b.try_set(MTMD_USE_GPU, 1u8).unwrap();
        b.try_set(MTMD_DEVICE, null).unwrap();
        b.try_set(MTMD_N_THREADS, 4i32).unwrap();
        b
    }

    fn valid_quantize_blob() -> Blob {
        let mut b = Blob([0u8; BLOB_SIZE]);
        b.try_set(QUANT_NTHREAD, 0i32).unwrap();
        b.try_set(QUANT_FTYPE, 9i32).unwrap();
        b.try_set(QUANT_ALLOW_REQUANTIZE, 0u8).unwrap();
        b
    }

    #[test]
    fn blob_read_write_roundtrip_and_boundary() {
        let mut b = Blob([0u8; BLOB_SIZE]);
        let dummy = 0u8;
        let ptr: *const c_void = (&dummy as *const u8).cast();

        b.try_set(0, 0xABu8).unwrap();
        b.try_set(3, 0x1234_5678u32).unwrap();
        b.try_set(12, -42i32).unwrap();
        b.try_set(24, ptr).unwrap();
        b.try_set(BLOB_SIZE - 4, 0xDEAD_BEEFu32).unwrap();
        assert_eq!(b.get_u32(BLOB_SIZE - 4).unwrap(), 0xDEAD_BEEF);

        b.try_set(BLOB_SIZE - 1, 0x7Fu8).unwrap();
        assert_eq!(b.get_u8(0).unwrap(), 0xAB);
        assert_eq!(b.get_u32(3).unwrap(), 0x1234_5678);
        assert_eq!(b.get_i32(12).unwrap(), -42);
        assert_eq!(b.get_ptr(24).unwrap(), ptr);
        assert_eq!(b.get_u8(BLOB_SIZE - 1).unwrap(), 0x7F);
    }

    #[test]
    fn blob_rejects_out_of_bounds_and_overflow() {
        let mut b = Blob([0u8; BLOB_SIZE]);

        let err = b.try_set(BLOB_SIZE, 1u8).unwrap_err();
        assert!(err.contains("ABI mismatch"), "{err}");

        let err = b.try_set(BLOB_SIZE - 3, 1u32).unwrap_err();
        assert!(err.contains("ABI mismatch"), "{err}");

        let err = b.try_set(usize::MAX, 1u32).unwrap_err();
        assert!(err.contains("ABI mismatch"), "{err}");

        assert!(b.get_u8(BLOB_SIZE).is_err());
        assert!(b.get_u32(BLOB_SIZE - 3).is_err());
        assert!(b.get_i32(usize::MAX).is_err());
        assert!(b.get_ptr(BLOB_SIZE - 1).is_err());
    }

    #[test]
    fn validate_model_params_accepts_defaults_and_rejects_mismatch() {
        let mut b = valid_model_blob();
        assert!(validate_model_params(&b).is_ok());

        for valid_layers in [0i32, -1, 999, i32::MAX] {
            b.try_set(MODEL_N_GPU_LAYERS_OFFSET, valid_layers).unwrap();
            assert!(validate_model_params(&b).is_ok());
        }

        b.try_set(MODEL_N_GPU_LAYERS_OFFSET, -2i32).unwrap();
        let err = validate_model_params(&b).unwrap_err();
        assert!(err.contains("libllama/libmtmd ABI mismatch"), "{err}");

        let bad_layers = 0x3f80_0000u32 as i32;
        b.try_set(MODEL_N_GPU_LAYERS_OFFSET, bad_layers).unwrap();
        assert!(validate_model_params(&b).is_err());

        let mut b = valid_model_blob();
        let dummy = 0u8;
        let non_null: *const c_void = (&dummy as *const u8).cast();
        b.try_set(MODEL_DEVICES_OFFSET, non_null).unwrap();
        let err = validate_model_params(&b).unwrap_err();
        assert!(err.contains("libllama/libmtmd ABI mismatch"), "{err}");
    }

    #[test]
    fn validate_context_params_accepts_defaults_and_rejects_mismatch() {
        let mut b = valid_context_blob();
        assert!(validate_context_params(&b).is_ok());

        b.try_set(CTX_N_CTX, 0u32).unwrap();
        b.try_set(CTX_N_OUTPUTS_MAX, u32::MAX).unwrap();
        b.try_set(CTX_N_OUTPUTS_MAX_PER_SEQ, u32::MAX).unwrap();
        assert!(validate_context_params(&b).is_ok());

        // Simulates older llama.cpp where pooling_type/attention_type (-1) sit at offsets 28/32.
        let mut shifted = valid_context_blob();
        shifted.try_set(CTX_N_THREADS, -1i32).unwrap();
        shifted.try_set(CTX_N_THREADS_BATCH, -1i32).unwrap();
        let err = validate_context_params(&shifted).unwrap_err();
        assert!(err.contains("libllama/libmtmd ABI mismatch"), "{err}");

        let mut bad = valid_context_blob();
        bad.try_set(CTX_N_BATCH, 0u32).unwrap();
        assert!(validate_context_params(&bad).is_err());

        let mut bad = valid_context_blob();
        bad.try_set(CTX_N_UBATCH, 4096u32).unwrap();
        assert!(validate_context_params(&bad).is_err());

        let mut bad = valid_context_blob();
        bad.try_set(CTX_N_SEQ_MAX, 0u32).unwrap();
        assert!(validate_context_params(&bad).is_err());

        let mut bad = valid_context_blob();
        bad.try_set(CTX_N_CTX, u32::MAX).unwrap();
        assert!(validate_context_params(&bad).is_err());

        let mut bad = valid_context_blob();
        bad.try_set(CTX_N_OUTPUTS_MAX, 0x3f80_0000u32).unwrap();
        assert!(validate_context_params(&bad).is_err());

        let mut bad = valid_context_blob();
        let bad_val = 0x3f80_0000u32;
        bad.try_set(CTX_N_OUTPUTS_MAX_PER_SEQ, bad_val).unwrap();
        assert!(validate_context_params(&bad).is_err());
    }

    #[test]
    fn validate_mtmd_params_accepts_defaults_and_rejects_mismatch() {
        let mut b = valid_mtmd_blob();
        assert!(validate_mtmd_params(&b).is_ok());

        b.try_set(MTMD_USE_GPU, 0u8).unwrap();
        assert!(validate_mtmd_params(&b).is_ok());

        b.try_set(MTMD_USE_GPU, 2u8).unwrap();
        let err = validate_mtmd_params(&b).unwrap_err();
        assert!(err.contains("libllama/libmtmd ABI mismatch"), "{err}");

        let mut b = valid_mtmd_blob();
        let dummy = 0u8;
        let non_null: *const c_void = (&dummy as *const u8).cast();
        b.try_set(MTMD_DEVICE, non_null).unwrap();
        let err = validate_mtmd_params(&b).unwrap_err();
        assert!(err.contains("libllama/libmtmd ABI mismatch"), "{err}");

        let mut b = valid_mtmd_blob();
        b.try_set(MTMD_N_THREADS, 0i32).unwrap();
        assert!(validate_mtmd_params(&b).is_err());
    }

    #[test]
    fn validate_quantize_params_accepts_defaults_and_rejects_mismatch() {
        let mut b = valid_quantize_blob();
        assert!(validate_quantize_params(&b).is_ok());

        b.try_set(QUANT_NTHREAD, 8i32).unwrap();
        b.try_set(QUANT_FTYPE, FTYPE_Q4_K_M).unwrap();
        b.try_set(QUANT_ALLOW_REQUANTIZE, 1u8).unwrap();
        assert!(validate_quantize_params(&b).is_ok());

        let mut bad = valid_quantize_blob();
        bad.try_set(QUANT_NTHREAD, -2i32).unwrap();
        let err = validate_quantize_params(&bad).unwrap_err();
        assert!(err.contains("libllama/libmtmd ABI mismatch"), "{err}");

        let mut bad = valid_quantize_blob();
        bad.try_set(QUANT_FTYPE, -1i32).unwrap();
        assert!(validate_quantize_params(&bad).is_err());

        let mut bad = valid_quantize_blob();
        bad.try_set(QUANT_ALLOW_REQUANTIZE, 2u8).unwrap();
        assert!(validate_quantize_params(&bad).is_err());
    }
}
