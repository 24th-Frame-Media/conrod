//! Finding vehicles and people in a frame.
//!
//! Runs on ONNX Runtime instead of ultralytics + torch. The shipped model is
//! YOLO26m exported by `tools/export_onnx.py`; any ultralytics export with the
//! same `[1, 84, N]` output works (the YOLO11s fallback included), decoded to
//! reproduce ultralytics box
//! for box: rectangular letterbox (ultralytics' predict() sets rect=True),
//! argmax over all 80 classes then the class filter, class-wise NMS, and
//! ultralytics' rescale. Then a few of the app's own rules: drop tiny boxes, drop boxes inside a
//! bigger one, keep the largest few, pad each into the crop to analyse.

use crate::imageops::Rgb;
use ort::ep;
use ort::session::Session;
use ort::value::Tensor;
use std::path::Path;

pub const IMGSZ: usize = 960;
const STRIDE: usize = 32;
const PAD: f32 = 114.0 / 255.0;
/// Offsets each class apart so NMS never compares boxes of different classes.
const CLASS_OFFSET: f64 = 7680.0;
/// A box filling this share of the frame is the subject, whatever the detector's
/// confidence: a race car close enough to fill a quarter of the frame is the
/// picture even when the model is only 0.3 sure (a 240Z filling the frame read
/// 0.32 at the album's 0.55 bar and was thrown away with the frame).
const DOMINANT_BOX_SHARE: f32 = 0.25;
/// The floor a dominant box may come from. Background clutter never fills a
/// quarter of the frame at this confidence.
const DOMINANT_CONF: f32 = 0.20;

/// The network size of the second look at a big vehicle box. YOLO26m's box
/// regression runs out of range near ~600 px of span at `IMGSZ` (its P5 ceiling),
/// which clips the front or rear off tight vehicles; at 640, the size the model
/// was trained at, the same car comes out whole and agrees with the 960 box to a
/// median 0.2% of its width on cars the 960 pass did not cut.
pub const FALLBACK_IMGSZ: usize = 640;
/// A vehicle box this long (longer side, in `IMGSZ` network pixels) is looked at
/// a second time at [`FALLBACK_IMGSZ`]. Measured on the 200 sampled main
/// subjects of Challenge Bathurst Friday (6960x4640): none under 450 px was more
/// than 10% short, 42% of those of 500-600 and 53% of those over 600 missed more
/// than 10% of their width (CHB_4925: the nose starts at x=2074 at 960, x=1275 at
/// 640 and in the frame; CHB_7494, 484 px, is 250 px short at the bumper). The
/// cut follows the car's size in network pixels, not the frame's, so it holds at
/// any frame size; 480 sits just under the first truncated frames.
const SATURATION_SPAN: f64 = 480.0;
/// A fallback box only stands in for a saturated one when they overlap this
/// much, so a car beside it can never be paired. A box cut short of half its true
/// width is not recovered: the 960 box stays.
const FALLBACK_MIN_IOU: f64 = 0.5;
/// COCO ids. The person id is `conrod-core`'s too, so the sport rules and the
/// detector cannot disagree about which class is a person.
pub use conrod_core::sport::PERSON;
pub const VEHICLES: [usize; 4] = [2, 3, 5, 7];
pub const PETS: [usize; 2] = [15, 16];
/// Every COCO animal: bird, cat, dog, horse, sheep, cow, elephant, bear,
/// zebra, giraffe. Wildlife shows up in any kind of album.
pub const ANIMALS: [usize; 10] = [14, 15, 16, 17, 18, 19, 20, 21, 22, 23];

/// The words a detection is labelled with: real COCO names, so an animal is never
/// called a vehicle in the facets. Anything the app does not name is a vehicle,
/// which is what every non-person, non-animal class in COCO is used for here.
pub fn class_name(id: usize) -> &'static str {
    match id {
        0 => "person",
        1 => "bicycle",
        2 => "car",
        3 => "motorcycle",
        4 => "airplane",
        5 => "bus",
        6 => "train",
        7 => "truck",
        8 => "boat",
        14 => "bird",
        15 => "cat",
        16 => "dog",
        17 => "horse",
        18 => "sheep",
        19 => "cow",
        20 => "elephant",
        21 => "bear",
        22 => "zebra",
        23 => "giraffe",
        32 => "sports ball",
        _ => "vehicle",
    }
}

/// The detector settings from `conrod/config.py`, with its defaults.
#[derive(Debug, Clone)]
pub struct DetectOptions {
    pub conf: f32,
    pub iou: f32,
    pub classes: Vec<usize>,
    /// Boxes whose longer side is under this share of the frame's short edge
    /// are background traffic, not the subject.
    pub min_box_fraction: f64,
    pub max_per_frame: usize,
    pub crop_padding: f64,
    /// A subject this much of the frame is analysed as the whole frame.
    pub dominant_subject_fraction: f64,
}

impl Default for DetectOptions {
    fn default() -> Self {
        DetectOptions {
            conf: 0.25,
            iou: 0.7,
            classes: VEHICLES.to_vec(),
            min_box_fraction: 0.08,
            max_per_frame: 8,
            crop_padding: 0.18,
            dominant_subject_fraction: 0.45,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Detection {
    pub class_id: usize,
    pub conf: f32,
    /// The detector's own box, frame pixels.
    pub bbox: [f64; 4],
    /// The padded box actually analysed.
    pub crop_box: [f64; 4],
}

impl Detection {
    pub fn area(&self) -> f64 {
        (self.bbox[2] - self.bbox[0]) * (self.bbox[3] - self.bbox[1])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    /// The GPU provider (DirectML on Windows) if it will take the model, else the CPU.
    Auto,
    Cpu,
    DirectMl,
}

pub struct Detector {
    session: Session,
    /// Look again at [`FALLBACK_IMGSZ`] at saturated vehicle boxes (see
    /// [`SATURATION_SPAN`]). On by default; off reproduces the plain 960 pass
    /// (for comparisons). A caller sharing the detector behind a lock reads it
    /// with the first pass.
    pub refine_big_boxes: bool,
    /// What is actually running, for the status area to say.
    pub device: &'static str,
}

/// Name of the GPU execution provider on this platform, for the status area.
#[cfg(windows)]
pub(crate) const GPU_EP_NAME: &str = "DirectML";
#[cfg(target_os = "linux")]
pub(crate) const GPU_EP_NAME: &str = "WebGPU";
#[cfg(not(any(windows, target_os = "linux")))]
pub(crate) const GPU_EP_NAME: &str = "GPU";

/// The GPU execution provider this build ships, as the worker ceiling sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuProvider {
    DirectMl,
    WebGpu,
    None,
}

#[cfg(windows)]
pub const GPU_PROVIDER: GpuProvider = GpuProvider::DirectMl;
#[cfg(target_os = "linux")]
pub const GPU_PROVIDER: GpuProvider = GpuProvider::WebGpu;
#[cfg(not(any(windows, target_os = "linux")))]
pub const GPU_PROVIDER: GpuProvider = GpuProvider::None;

/// How many detector sessions to open for a requested count.
///
/// On Linux every session runs on the one Dawn context over Vulkan, and two
/// ORT sessions on it have corrupted the driver's heap mid-scan, so the ceiling
/// is one however many the settings ask for. Windows DirectML stays within the
/// existing cap (two); other platforms have no GPU provider and run one.
pub fn detect_workers_for(requested: i64, cap: i64) -> i64 {
    detect_workers_with(requested, cap, GPU_PROVIDER)
}

/// The pure mapping behind [`detect_workers_for`], so the tests run anywhere.
fn detect_workers_with(requested: i64, cap: i64, provider: GpuProvider) -> i64 {
    match provider {
        GpuProvider::DirectMl => conrod_core::settings::clamp_workers(requested, cap, 1),
        GpuProvider::WebGpu | GpuProvider::None => 1,
    }
}

/// The GPU execution provider: DirectML on Windows (any DirectX 12 GPU, nothing
/// to install), WebGPU on Linux (Dawn over Vulkan, so any Vulkan GPU, no ROCm or
/// CUDA; needs `libwebgpu_dawn.so` beside the binary). Other platforms ship no
/// GPU provider, so this is an error and `Device::Auto` falls back to the CPU.
#[cfg(windows)]
pub(crate) fn gpu_ep() -> Result<ort::ep::ExecutionProviderDispatch, String> {
    Ok(ep::DirectML::default().build().error_on_failure())
}

#[cfg(target_os = "linux")]
pub(crate) fn gpu_ep() -> Result<ort::ep::ExecutionProviderDispatch, String> {
    // No Vulkan device, no attempt: a failed WebGPU attempt still leaves a
    // Dawn instance in ORT's global environment that segfaults process exit
    // (see `vulkan_adapter_present`), so every caller must take its CPU
    // fallback here instead. This is the one place all Linux GPU attempts
    // (detector, embedder, classifier, taste, quality) pass through.
    if !vulkan_adapter_present() {
        return Err("no Vulkan device".to_string());
    }
    Ok(ep::WebGPU::default().build().error_on_failure())
}

#[cfg(not(any(windows, target_os = "linux")))]
pub(crate) fn gpu_ep() -> Result<ort::ep::ExecutionProviderDispatch, String> {
    Err("no GPU execution provider on this platform".to_string())
}

/// Whether Vulkan can offer a physical device, asked of the loader Dawn
/// would use, before any Dawn instance exists. Asked once per process.
///
/// A WebGPU attempt that fails at this stage (no loader, no driver, no
/// device) has already created a Dawn instance inside ORT's global
/// environment, and that instance is destroyed while the process exits,
/// after `libwebgpu_dawn.so`'s own teardown: its `EventManager` then calls
/// a cleared initializer through `pthread_once` and the process segfaults
/// after every result has already been printed. Falling back to the CPU
/// must therefore happen *before* the attempt, not after its failure, on
/// machines where it is known in advance to fail.
#[cfg(target_os = "linux")]
fn vulkan_adapter_present() -> bool {
    static PRESENT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PRESENT.get_or_init(vulkan_adapter_present_uncached)
}

#[cfg(target_os = "linux")]
fn vulkan_adapter_present_uncached() -> bool {
    use std::ffi::{c_char, c_void};
    #[repr(C)]
    struct ApplicationInfo {
        s_type: u32,
        p_next: *const c_void,
        p_application_name: *const c_char,
        application_version: u32,
        p_engine_name: *const c_char,
        engine_version: u32,
        api_version: u32,
    }
    #[repr(C)]
    struct InstanceCreateInfo {
        s_type: u32,
        p_next: *const c_void,
        flags: u32,
        p_application_info: *const ApplicationInfo,
        enabled_layer_count: u32,
        pp_enabled_layer_names: *const *const c_char,
        enabled_extension_count: u32,
        pp_enabled_extension_names: *const *const c_char,
    }
    type CreateInstance =
        unsafe extern "C" fn(*const InstanceCreateInfo, *const c_void, *mut *mut c_void) -> i32;
    type EnumerateDevices = unsafe extern "C" fn(*mut c_void, *mut u32, *mut *mut c_void) -> i32;
    type DestroyInstance = unsafe extern "C" fn(*mut c_void, *const c_void);

    // SAFETY: dlopening the system Vulkan loader by name is the loader
    // search Dawn itself performs; nothing runs from it until the symbols
    // below are resolved.
    let Ok(lib) = (unsafe { libloading::Library::new("libvulkan.so.1") }) else {
        return false;
    };
    // SAFETY: the loader stays loaded for the whole check, the structs above
    // match the Vulkan ABI, and every pointer handed over is null or a live
    // stack value.
    unsafe {
        let (Ok(create), Ok(enumerate), Ok(destroy)) = (
            lib.get::<CreateInstance>(b"vkCreateInstance\0"),
            lib.get::<EnumerateDevices>(b"vkEnumeratePhysicalDevices\0"),
            lib.get::<DestroyInstance>(b"vkDestroyInstance\0"),
        ) else {
            return false;
        };
        let app = ApplicationInfo {
            s_type: 0, // VK_STRUCTURE_TYPE_APPLICATION_INFO
            p_next: std::ptr::null(),
            p_application_name: std::ptr::null(),
            application_version: 0,
            p_engine_name: std::ptr::null(),
            engine_version: 0,
            api_version: 1 << 22, // VK_MAKE_API_VERSION(0, 1, 0, 0)
        };
        let info = InstanceCreateInfo {
            s_type: 1, // VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO
            p_next: std::ptr::null(),
            flags: 0,
            p_application_info: &app,
            enabled_layer_count: 0,
            pp_enabled_layer_names: std::ptr::null(),
            enabled_extension_count: 0,
            pp_enabled_extension_names: std::ptr::null(),
        };
        let mut instance: *mut c_void = std::ptr::null_mut();
        if create(&info, std::ptr::null(), &mut instance) != 0 {
            return false;
        }
        let mut count: u32 = 0;
        let found = enumerate(instance, &mut count, std::ptr::null_mut()) == 0 && count > 0;
        destroy(instance, std::ptr::null());
        found
    }
}

/// One `Arc<Environment>` held for the process after a failed WebGPU
/// creation on Linux (see [`open_gpu_session`]).
#[cfg(target_os = "linux")]
static PINNED_ENVIRONMENT: std::sync::OnceLock<std::sync::Arc<ort::environment::Environment>> =
    std::sync::OnceLock::new();

/// RAII pin for [`open_gpu_session`]: holds one environment reference
/// while WebGPU registration and commit run. Dropping it armed (error
/// return or unwinding) moves the reference into `slot`, keeping the
/// environment alive for the process; disarming on success releases it.
///
/// Why: #33's exit crash (GDB-verified) is `release_env_on_exit` ->
/// `Arc<Environment>::drop_slow` -> `ReleaseEnv` ->
/// `WebGpuContextFactory::Cleanup` -> Dawn `EventManager` destructor ->
/// `RequestAdapter` callback -> null, because fini reaches ORT's
/// environment release after `libwebgpu_dawn`'s own teardown while a
/// failed attempt's half-created Dawn instance is still inside it.
/// Retaining one reference means fini drops only ORT's own, `ReleaseEnv`
/// never runs, and `Cleanup` is never called into finalized Dawn.
#[cfg(target_os = "linux")]
struct EnvironmentPin<'a> {
    env: Option<std::sync::Arc<ort::environment::Environment>>,
    slot: &'a std::sync::OnceLock<std::sync::Arc<ort::environment::Environment>>,
}

#[cfg(target_os = "linux")]
impl<'a> EnvironmentPin<'a> {
    fn new(
        slot: &'a std::sync::OnceLock<std::sync::Arc<ort::environment::Environment>>,
        env: std::sync::Arc<ort::environment::Environment>,
    ) -> Self {
        Self {
            env: Some(env),
            slot,
        }
    }

    fn disarm(&mut self) {
        self.env = None;
    }
}

#[cfg(target_os = "linux")]
impl Drop for EnvironmentPin<'_> {
    fn drop(&mut self) {
        if let Some(env) = self.env.take() {
            if self.slot.set(env).is_err() {
                // Another guard pinned first; the slot holds a reference either way.
                debug_assert!(self.slot.get().is_some());
            }
        }
    }
}

/// Open `model` on the GPU provider using `builder`.
///
/// `gpu_ep()` runs first, so a failed Vulkan preflight (WebGPU never
/// attempted) returns before any pinning. On Linux the environment is
/// then acquired with `?` and held by an [`EnvironmentPin`] across
/// registration and commit: failure or unwinding through either retains
/// it in `PINNED_ENVIRONMENT`; success disarms the guard and releases
/// it. Off Linux there is no guard.
pub(crate) fn open_gpu_session(
    builder: ort::session::builder::SessionBuilder,
    model: &Path,
) -> Result<Session, String> {
    let ep = gpu_ep()?;
    #[cfg(target_os = "linux")]
    let mut pin = EnvironmentPin::new(
        &PINNED_ENVIRONMENT,
        ort::environment::Environment::current().map_err(|e| e.to_string())?,
    );
    let mut builder = builder
        .with_execution_providers([ep])
        .map_err(|e| e.to_string())?;
    let session = builder.commit_from_file(model).map_err(|e| e.to_string())?;
    #[cfg(target_os = "linux")]
    pin.disarm();
    Ok(session)
}

/// Open an ONNX session with the requested provider. Shared by detector,
/// plate detector/reader, and the similarity embedder.
pub(crate) fn open_session(
    model: &Path,
    device: Device,
) -> Result<(Session, &'static str), String> {
    let open = |gpu: bool| -> Result<Session, String> {
        let fail = |e: ort::Error<ort::session::builder::SessionBuilder>| e.to_string();
        let mut builder = Session::builder().map_err(|e| e.to_string())?;
        if gpu {
            return open_gpu_session(builder, model);
        }
        // A share of the cores, so several CPU sessions can run side by side.
        let threads = (std::thread::available_parallelism().map_or(4, |n| n.get()) / 4).max(1);
        builder = builder.with_intra_threads(threads).map_err(fail)?;
        builder = builder
            .with_execution_providers([ep::CPU::default().build()])
            .map_err(fail)?;
        builder.commit_from_file(model).map_err(|e| e.to_string())
    };
    match device {
        Device::Cpu => Ok((open(false)?, "CPU")),
        Device::DirectMl => Ok((open(true)?, GPU_EP_NAME)),
        Device::Auto => {
            // A provider that panics while creating (rather than returning an
            // error) still falls back to the CPU for this session. A segfault
            // in the driver cannot be caught; the worker ceiling is the real
            // guard against that.
            let gpu = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| open(true)));
            match gpu {
                Ok(Ok(session)) => Ok((session, GPU_EP_NAME)),
                Ok(Err(_)) | Err(_) => Ok((open(false)?, "CPU")),
            }
        }
    }
}

impl Detector {
    pub fn load(model: &Path, device: Device) -> Result<Detector, String> {
        let (session, device) = open_session(model, device)?;
        Ok(Detector {
            session,
            refine_big_boxes: true,
            device,
        })
    }

    /// Find subjects in one upright frame, with detect.py's rules applied and
    /// big vehicle boxes re-checked at [`FALLBACK_IMGSZ`] (see [`Detector::raw`]).
    pub fn detect(
        &mut self,
        frame: &Rgb,
        options: &DetectOptions,
    ) -> Result<Vec<Detection>, String> {
        if frame.width == 0 || frame.height == 0 {
            return Ok(Vec::new());
        }
        let boxes = self.raw(frame, options)?;
        Ok(filter_boxes(boxes, frame.width, frame.height, options))
    }

    /// The plain `IMGSZ` pass with detect.py's rules applied, for a frame
    /// already run through `letterbox`, and no second look: probes that compare
    /// sizes use it. The scan does not (see `raw_letterboxed`).
    pub fn detect_letterboxed(
        &mut self,
        input: Letterboxed,
        options: &DetectOptions,
    ) -> Result<Vec<Detection>, String> {
        let (width, height) = input.frame;
        let boxes = self.run(input, options)?;
        Ok(filter(boxes, width, height, options))
    }

    /// The plain `IMGSZ` network pass for a frame already run through
    /// `letterbox`: that resize is the costly, parallelisable half, so a caller
    /// sharing this detector behind a lock does it before taking the lock and
    /// holds it only for the network. That caller then runs
    /// [`refine_with_fallback`] (which resizes again outside the lock and takes
    /// the lock only for the second network pass) and [`filter_boxes`].
    pub fn raw_letterboxed(
        &mut self,
        input: Letterboxed,
        options: &DetectOptions,
    ) -> Result<Vec<(usize, f32, [f64; 4])>, String> {
        self.run(input, options)
    }

    /// What the network found, as ultralytics would report it (class,
    /// confidence, box in frame pixels), with saturated vehicle boxes re-checked
    /// at [`FALLBACK_IMGSZ`] ([`refine_with_fallback`]). The evaluation harnesses
    /// read boxes through this, so they see what a scan sees. For the plain
    /// pass use [`Detector::raw_letterboxed`].
    pub fn raw(
        &mut self,
        frame: &Rgb,
        options: &DetectOptions,
    ) -> Result<Vec<(usize, f32, [f64; 4])>, String> {
        if frame.width == 0 || frame.height == 0 {
            return Ok(Vec::new());
        }
        let boxes = self.run(letterbox(frame), options)?;
        let enabled = self.refine_big_boxes;
        Ok(refine_with_fallback(boxes, frame, enabled, |input| {
            self.run(input, options)
        }))
    }
    /// Diagnostics: every anchor of the class filter above `conf`, before any
    /// NMS, in frame pixels, at network size `imgsz`. Same decode as `run`.
    pub fn candidates(
        &mut self,
        frame: &Rgb,
        classes: &[usize],
        conf: f32,
        imgsz: usize,
    ) -> Result<Vec<(usize, f32, [f64; 4])>, String> {
        if frame.width == 0 || frame.height == 0 || imgsz == 0 {
            return Ok(Vec::new());
        }
        let mut input = letterbox_at(frame, imgsz);
        if input.width == 0 || input.height == 0 || !input.gain.is_finite() || input.gain <= 0.0 {
            return Ok(Vec::new());
        }
        let dims = [1usize, 3, input.height, input.width];
        let tensor = Tensor::from_array((dims, std::mem::take(&mut input.tensor)))
            .map_err(|e| e.to_string())?;
        let outputs = self
            .session
            .run(ort::inputs![tensor])
            .map_err(|e| e.to_string())?;
        with_yolo_output(&outputs, |anchors, raw| {
            let (fw, fh) = (input.frame.0 as f64, input.frame.1 as f64);
            let mut out = Vec::new();
            for a in 0..anchors {
                let (mut best, mut cls) = (f32::MIN, 0);
                for c in 0..80 {
                    let s = raw[(4 + c) * anchors + a];
                    if s.is_finite() && s > best {
                        best = s;
                        cls = c;
                    }
                }
                let (cx, cy, w, h) = (
                    raw[a],
                    raw[anchors + a],
                    raw[2 * anchors + a],
                    raw[3 * anchors + a],
                );
                if !(best.is_finite()
                    && cx.is_finite()
                    && cy.is_finite()
                    && w.is_finite()
                    && h.is_finite())
                    || best <= conf
                    || !classes.contains(&cls)
                {
                    continue;
                }
                let mut b = [cx - w / 2.0, cy - h / 2.0, cx + w / 2.0, cy + h / 2.0].map(f64::from);
                b[0] = ((b[0] - input.pad.0) / input.gain).clamp(0.0, fw);
                b[2] = ((b[2] - input.pad.0) / input.gain).clamp(0.0, fw);
                b[1] = ((b[1] - input.pad.1) / input.gain).clamp(0.0, fh);
                b[3] = ((b[3] - input.pad.1) / input.gain).clamp(0.0, fh);
                out.push((cls, best, b));
            }
            out.sort_by(|a, b| b.1.total_cmp(&a.1));
            out
        })
    }

    fn run(
        &mut self,
        mut input: Letterboxed,
        options: &DetectOptions,
    ) -> Result<Vec<(usize, f32, [f64; 4])>, String> {
        if input.width == 0
            || input.height == 0
            || input.frame.0 == 0
            || input.frame.1 == 0
            || !input.gain.is_finite()
            || input.gain <= 0.0
        {
            return Ok(Vec::new());
        }
        let dims = [1usize, 3, input.height, input.width];
        let tensor = Tensor::from_array((dims, std::mem::take(&mut input.tensor)))
            .map_err(|e| e.to_string())?;
        let outputs = self
            .session
            .run(ort::inputs![tensor])
            .map_err(|e| e.to_string())?;
        with_yolo_output(&outputs, |anchors, raw| {
            decode(raw, anchors, &input, options)
        })
    }
}

fn with_yolo_output<T>(
    outputs: &ort::session::SessionOutputs<'_>,
    f: impl FnOnce(usize, &[f32]) -> T,
) -> Result<T, String> {
    let output = outputs
        .values()
        .next()
        .ok_or_else(|| "detector returned no outputs".to_string())?;
    let (shape, raw) = output
        .try_extract_tensor::<f32>()
        .map_err(|e| e.to_string())?;
    if shape.len() != 3 || shape[0] < 1 || shape[1] < 84 || shape[2] < 0 {
        return Err(format!("unexpected detector output shape {:?}", &shape[..]));
    }
    let anchors = shape[2] as usize;
    let needed = 84usize
        .checked_mul(anchors)
        .ok_or_else(|| "detector output size overflow".to_string())?;
    if raw.len() < needed {
        return Err(format!(
            "detector output truncated: {} < {}",
            raw.len(),
            needed
        ));
    }
    Ok(f(anchors, raw))
}

pub struct Letterboxed {
    pub tensor: Vec<f32>,
    pub width: usize,
    pub height: usize,
    gain: f64,
    pad: (f64, f64),
    frame: (usize, usize),
}

/// ultralytics' LetterBox(auto=True): long edge to IMGSZ, each side padded
/// only up to the next multiple of 32, centred with its -0.1/+0.1 rounding.
pub fn letterbox(frame: &Rgb) -> Letterboxed {
    letterbox_at(frame, IMGSZ)
}

/// `letterbox` at another network size (diagnostics only).
pub fn letterbox_at(frame: &Rgb, imgsz: usize) -> Letterboxed {
    let (fw, fh) = (frame.width, frame.height);
    if fw == 0 || fh == 0 || imgsz == 0 {
        return Letterboxed {
            tensor: Vec::new(),
            width: 0,
            height: 0,
            gain: 1.0,
            pad: (0.0, 0.0),
            frame: (fw, fh),
        };
    }
    let r = (imgsz as f64 / fh as f64).min(imgsz as f64 / fw as f64);
    let (new_w, new_h) = (
        ((fw as f64 * r).round() as usize).clamp(1, imgsz),
        ((fh as f64 * r).round() as usize).clamp(1, imgsz),
    );
    let resized = if (new_w, new_h) == (fw, fh) {
        frame.clone()
    } else {
        frame.resize_cv2_linear(new_w, new_h)
    };
    let dw = ((imgsz - new_w) % STRIDE) as f64 / 2.0;
    let dh = ((imgsz - new_h) % STRIDE) as f64 / 2.0;
    let (top, bottom) = ((dh - 0.1).round() as usize, (dh + 0.1).round() as usize);
    let (left, right) = ((dw - 0.1).round() as usize, (dw + 0.1).round() as usize);
    let (width, height) = (new_w + left + right, new_h + top + bottom);
    let plane = width * height;
    let mut tensor = vec![PAD; plane * 3];
    for y in 0..new_h {
        for x in 0..new_w {
            let s = (y * new_w + x) * 3;
            let d = (y + top) * width + x + left;
            for c in 0..3 {
                tensor[c * plane + d] = f32::from(resized.data[s + c]) / 255.0;
            }
        }
    }
    // ultralytics' scale_boxes recomputes these from the padded input.
    let gain = (height as f64 / fh as f64).min(width as f64 / fw as f64);
    let pad_x = ((width as f64 - (fw as f64 * gain).round()) / 2.0 - 0.1).round();
    let pad_y = ((height as f64 - (fh as f64 * gain).round()) / 2.0 - 0.1).round();
    Letterboxed {
        tensor,
        width,
        height,
        gain,
        pad: (pad_x, pad_y),
        frame: (fw, fh),
    }
}

fn iou(a: &[f64; 4], b: &[f64; 4]) -> f64 {
    let ix = (a[2].min(b[2]) - a[0].max(b[0])).max(0.0);
    let iy = (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
    let inter = ix * iy;
    let union = (a[2] - a[0]) * (a[3] - a[1]) + (b[2] - b[0]) * (b[3] - b[1]) - inter;
    if union > 0.0 {
        inter / union
    } else {
        0.0
    }
}

/// True when a box's longer side, at `IMGSZ`, reaches [`SATURATION_SPAN`].
pub fn box_saturated(bbox: &[f64; 4], width: usize, height: usize) -> bool {
    let scale = IMGSZ as f64 / width.max(height).max(1) as f64;
    (bbox[2] - bbox[0]).max(bbox[3] - bbox[1]) * scale >= SATURATION_SPAN
}

/// True when any vehicle box is saturated. People and animals never are: the
/// ceiling is measured on cars, and their boxes are not stretched.
pub fn any_box_saturated(boxes: &[(usize, f32, [f64; 4])], width: usize, height: usize) -> bool {
    boxes
        .iter()
        .any(|(class, _, b)| VEHICLES.contains(class) && box_saturated(b, width, height))
}

/// Stretch each saturated vehicle box of `primary` (the 960 pass) to the union of
/// itself and the vehicle box of `fallback` (the 640 pass) that overlaps it most,
/// when the two overlap by at least [`FALLBACK_MIN_IOU`]. Class and confidence stay
/// the 960 box's (a race car the 640 pass calls a truck is still the same car).
/// Each fallback box serves one primary box, best pair first, so two cars side by
/// side cannot both take the same box. Small boxes, non-vehicles and boxes with
/// no partner are left as they are.
///
/// The union, not the 640 box alone: the 960 box is only ever too short, but the
/// 640 box is not always the wider one (6404: the 960 box ends 23 px further
/// right), and the union can never lose ground the 960 pass found.
pub fn merge_fallback_boxes(
    mut primary: Vec<(usize, f32, [f64; 4])>,
    fallback: Vec<(usize, f32, [f64; 4])>,
    width: usize,
    height: usize,
) -> Vec<(usize, f32, [f64; 4])> {
    let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
    for (i, a) in primary.iter().enumerate() {
        if !VEHICLES.contains(&a.0) || !box_saturated(&a.2, width, height) {
            continue;
        }
        for (j, b) in fallback.iter().enumerate() {
            if !VEHICLES.contains(&b.0) {
                continue;
            }
            let overlap = iou(&a.2, &b.2);
            if overlap >= FALLBACK_MIN_IOU {
                pairs.push((overlap, i, j));
            }
        }
    }
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (mut done_primary, mut done_fallback) =
        (vec![false; primary.len()], vec![false; fallback.len()]);
    for (_, i, j) in pairs {
        if done_primary[i] || done_fallback[j] {
            continue;
        }
        done_primary[i] = true;
        done_fallback[j] = true;
        let (a, b) = (&mut primary[i].2, &fallback[j].2);
        a[0] = a[0].min(b[0]);
        a[1] = a[1].min(b[1]);
        a[2] = a[2].max(b[2]);
        a[3] = a[3].max(b[3]);
    }
    primary
}

/// The one place the second look is decided and merged. When `enabled` and any
/// vehicle box in `boxes` (the `IMGSZ` pass) is saturated, `frame` is resized to
/// [`FALLBACK_IMGSZ`] here, in the caller's thread, and handed to `second`, which
/// runs the network (a caller behind a lock takes the lock only inside it). A
/// failed second look leaves the 960 boxes: it never fails the frame.
///
/// The merge runs before [`filter_boxes`], so the dominant share,
/// inside-a-bigger-one, keep-largest and crop-padding rules all see the corrected
/// extent.
pub fn refine_with_fallback(
    boxes: Vec<(usize, f32, [f64; 4])>,
    frame: &Rgb,
    enabled: bool,
    second: impl FnOnce(Letterboxed) -> Result<Vec<(usize, f32, [f64; 4])>, String>,
) -> Vec<(usize, f32, [f64; 4])> {
    if !enabled || !any_box_saturated(&boxes, frame.width, frame.height) {
        return boxes;
    }
    match second(letterbox_at(frame, FALLBACK_IMGSZ)) {
        Ok(fallback) => merge_fallback_boxes(boxes, fallback, frame.width, frame.height),
        Err(_) => boxes,
    }
}

/// Apply Conrod's post-detection rules to raw boxes (after
/// [`refine_with_fallback`]).
pub fn filter_boxes(
    boxes: Vec<(usize, f32, [f64; 4])>,
    width: usize,
    height: usize,
    options: &DetectOptions,
) -> Vec<Detection> {
    filter(boxes, width, height, options)
}
/// `[1, 84, N]` -> boxes in frame pixels.
fn decode(
    raw: &[f32],
    anchors: usize,
    input: &Letterboxed,
    options: &DetectOptions,
) -> Vec<(usize, f32, [f64; 4])> {
    if anchors == 0
        || input.width == 0
        || input.height == 0
        || !input.gain.is_finite()
        || input.gain <= 0.0
        || 84usize.checked_mul(anchors).is_none_or(|n| raw.len() < n)
    {
        return Vec::new();
    }
    let mut found: Vec<(usize, f32, [f64; 4])> = Vec::new();
    for a in 0..anchors {
        let (mut best, mut cls) = (f32::MIN, 0);
        for c in 0..80 {
            let s = raw[(4 + c) * anchors + a];
            if s.is_finite() && s > best {
                best = s;
                cls = c;
            }
        }
        let (cx, cy, w, h) = (
            raw[a],
            raw[anchors + a],
            raw[2 * anchors + a],
            raw[3 * anchors + a],
        );
        if !(best.is_finite() && cx.is_finite() && cy.is_finite() && w.is_finite() && h.is_finite())
        {
            continue;
        }
        // A box that fills the frame is the subject even below the album's bar:
        // confidence is about clutter, and a car close enough to fill a quarter
        // of the picture is not clutter.
        let share = (w * h) / (input.width * input.height) as f32;
        let dominant = best > DOMINANT_CONF && share >= DOMINANT_BOX_SHARE;
        if (best <= options.conf && !dominant) || !options.classes.contains(&cls) {
            continue;
        }
        let b = [cx - w / 2.0, cy - h / 2.0, cx + w / 2.0, cy + h / 2.0].map(f64::from);
        found.push((cls, best, b));
    }
    found.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut kept: Vec<(usize, f32, [f64; 4])> = Vec::new();
    for d in found {
        let shifted = |b: &[f64; 4], c: usize| b.map(|v| v + c as f64 * CLASS_OFFSET);
        if kept
            .iter()
            .all(|k| iou(&shifted(&k.2, k.0), &shifted(&d.2, d.0)) <= f64::from(options.iou))
        {
            kept.push(d);
        }
    }
    kept.truncate(300);
    let (fw, fh) = (input.frame.0 as f64, input.frame.1 as f64);
    for d in &mut kept {
        let b = &mut d.2;
        b[0] = ((b[0] - input.pad.0) / input.gain).clamp(0.0, fw);
        b[2] = ((b[2] - input.pad.0) / input.gain).clamp(0.0, fw);
        b[1] = ((b[1] - input.pad.1) / input.gain).clamp(0.0, fh);
        b[3] = ((b[3] - input.pad.1) / input.gain).clamp(0.0, fh);
    }
    kept
}

/// detect.py's rules on top of the detector's boxes.
fn filter(
    boxes: Vec<(usize, f32, [f64; 4])>,
    width: usize,
    height: usize,
    options: &DetectOptions,
) -> Vec<Detection> {
    let min_edge = width.min(height) as f64 * options.min_box_fraction;
    let mut found: Vec<Detection> = boxes
        .into_iter()
        .filter(|(_, _, b)| (b[2] - b[0]).max(b[3] - b[1]) >= min_edge)
        .map(|(class_id, conf, bbox)| Detection {
            class_id,
            conf,
            bbox,
            crop_box: expand_box(bbox, width, height, options),
        })
        .collect();
    // Largest first, stable sort so ties keep their detection order.
    found.sort_by(|a, b| b.area().total_cmp(&a.area()));
    let mut kept: Vec<Detection> = Vec::new();
    for det in found {
        if kept
            .iter()
            .all(|bigger| overlap_fraction(&det.bbox, &bigger.bbox) <= 0.75)
        {
            kept.push(det);
        }
    }
    kept.truncate(options.max_per_frame);
    kept
}

/// How much of `inner` lies inside `outer`.
fn overlap_fraction(inner: &[f64; 4], outer: &[f64; 4]) -> f64 {
    let (ix1, iy1) = (inner[0].max(outer[0]), inner[1].max(outer[1]));
    let (ix2, iy2) = (inner[2].min(outer[2]), inner[3].min(outer[3]));
    if ix2 <= ix1 || iy2 <= iy1 {
        return 0.0;
    }
    let area = (inner[2] - inner[0]) * (inner[3] - inner[1]);
    if area > 0.0 {
        (ix2 - ix1) * (iy2 - iy1) / area
    } else {
        0.0
    }
}

/// Pad a box proportionally; a subject filling the frame is the whole frame.
pub fn expand_box(b: [f64; 4], width: usize, height: usize, options: &DetectOptions) -> [f64; 4] {
    let (w, h) = (width as f64, height as f64);
    let frame_area = (w * h).max(1.0);
    if (b[2] - b[0]) * (b[3] - b[1]) / frame_area >= options.dominant_subject_fraction {
        return [0.0, 0.0, w, h];
    }
    let (px, py) = (
        (b[2] - b[0]) * options.crop_padding,
        (b[3] - b[1]) * options.crop_padding,
    );
    [
        (b[0] - px).max(0.0),
        (b[1] - py).max(0.0),
        (b[2] + px).min(w),
        (b[3] + py).min(h),
    ]
}

#[cfg(test)]
mod tests {
    use super::{
        any_box_saturated, box_saturated, class_name, decode, detect_workers_with,
        merge_fallback_boxes, refine_with_fallback, DetectOptions, GpuProvider, Letterboxed,
        ANIMALS,
    };
    use crate::imageops::Rgb;

    type B = (usize, f32, [f64; 4]);

    /// A 6960x4640 frame's boxes: 480 net px is 3480 frame px.
    const W: usize = 6960;
    const H: usize = 4640;

    #[cfg(target_os = "linux")]
    #[test]
    fn no_vulkan_drivers_means_no_adapter() {
        // Ask the loader for a driver that does not exist: instance creation
        // then offers no device (and with no loader at all the answer is the
        // same), so the preflight must say there is no adapter and
        // `Device::Auto` never makes the WebGPU attempt whose failed Dawn
        // instance segfaults the process on its way out. (Pointing
        // VK_ICD_FILENAMES at /dev/null is not enough: some loaders fall
        // through an unparseable manifest to the default ICD directories.)
        let names = [
            "VK_ICD_FILENAMES",
            "VK_DRIVER_FILES",
            "VK_LOADER_DRIVERS_SELECT",
        ];
        let before: Vec<_> = names.iter().map(std::env::var_os).collect();
        std::env::set_var("VK_ICD_FILENAMES", "/dev/null");
        std::env::set_var("VK_DRIVER_FILES", "/dev/null");
        std::env::set_var("VK_LOADER_DRIVERS_SELECT", "conrod-no-such-driver");
        let present = super::vulkan_adapter_present_uncached();
        for (name, value) in names.iter().zip(before) {
            match value {
                Some(v) => std::env::set_var(name, v),
                None => std::env::remove_var(name),
            }
        }
        assert!(!present);
    }

    /// The pin releases on success (disarm) and retains on drop or
    /// unwinding, using a local slot so the process-wide pin is untouched.
    /// Creating the (CPU-only) environment here touches no WebGPU.
    #[cfg(target_os = "linux")]
    #[test]
    fn environment_pin_releases_on_disarm_and_retains_on_drop_or_unwind() {
        use super::EnvironmentPin;
        use std::sync::OnceLock;
        let env = ort::environment::Environment::current()
            .expect("ORT environment available in this build");
        let slot = OnceLock::new();
        {
            let mut pin = EnvironmentPin::new(&slot, env.clone());
            pin.disarm();
        }
        assert!(slot.get().is_none(), "disarmed guard must not retain");
        {
            let _pin = EnvironmentPin::new(&slot, env.clone());
        }
        assert!(slot.get().is_some(), "dropping an armed guard must retain");

        let unwound = OnceLock::new();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _pin = EnvironmentPin::new(&unwound, env.clone());
            panic!("simulated failed WebGPU creation");
        }));
        assert!(result.is_err());
        assert!(unwound.get().is_some(), "unwinding must retain");
    }

    #[test]
    fn webgpu_caps_detector_sessions_at_one() {
        // The shipped default, a user asking for more, and a nonsense value
        // all run one session on the shared Dawn context.
        for requested in [1, 2, 4, 40, 0, -2] {
            assert_eq!(
                detect_workers_with(requested, 2, GpuProvider::WebGpu),
                1,
                "requested {requested}"
            );
        }
    }

    #[test]
    fn directml_keeps_the_existing_clamp() {
        assert_eq!(detect_workers_with(2, 2, GpuProvider::DirectMl), 2);
        assert_eq!(detect_workers_with(4, 2, GpuProvider::DirectMl), 2);
        assert_eq!(detect_workers_with(1, 2, GpuProvider::DirectMl), 1);
        assert_eq!(detect_workers_with(0, 2, GpuProvider::DirectMl), 1);
    }

    #[test]
    fn no_gpu_provider_runs_one_detector() {
        assert_eq!(detect_workers_with(4, 2, GpuProvider::None), 1);
    }

    #[test]
    fn a_big_cut_box_is_stretched_to_the_640_one() {
        // CHB_4925: nose cut at 960, whole at 640.
        let first: Vec<B> = vec![(2, 0.93, [2074.0, 1552.0, 6161.0, 3292.0])];
        let second: Vec<B> = vec![(2, 0.96, [1275.0, 1544.0, 6182.0, 3281.0])];
        let merged = merge_fallback_boxes(first, second, W, H);
        assert_eq!(merged[0].2, [1275.0, 1544.0, 6182.0, 3292.0]);
        assert_eq!((merged[0].0, merged[0].1), (2, 0.93), "class and conf stay");
    }

    #[test]
    fn a_full_frame_box_recovers_its_clipped_front() {
        // A 4096x2720 frame: the 960 pass caps near 600 px (1321..3874), the 640
        // pass returns the whole car (400..3891).
        let clipped: B = (2, 0.88, [1321.0, 534.0, 3874.0, 2289.0]);
        let distant: B = (2, 0.91, [100.0, 100.0, 600.0, 400.0]);
        let full: B = (2, 0.89, [400.0, 534.0, 3891.0, 2289.0]);
        assert!(box_saturated(&clipped.2, 4096, 2720));
        assert!(!box_saturated(&distant.2, 4096, 2720));
        assert!(any_box_saturated(&[clipped, distant], 4096, 2720));
        let merged = merge_fallback_boxes(vec![clipped, distant], vec![full], 4096, 2720);
        assert_eq!(
            merged[0].2, full.2,
            "the saturated box adopts the whole car"
        );
        assert_eq!(merged[1].2, distant.2, "the distant box is untouched");
    }

    #[test]
    fn the_union_keeps_what_the_960_pass_found() {
        // As 6404: the 960 box reaches 23 px past the 640 one on the right.
        let first: Vec<B> = vec![(2, 0.59, [2000.0, 1881.0, 5671.0, 3186.0])];
        let second: Vec<B> = vec![(2, 0.87, [1730.0, 1858.0, 5648.0, 3181.0])];
        let merged = merge_fallback_boxes(first, second, W, H);
        assert_eq!(merged[0].2, [1730.0, 1858.0, 5671.0, 3186.0]);
    }

    #[test]
    fn a_small_box_is_untouched() {
        let first: Vec<B> = vec![(2, 0.9, [100.0, 100.0, 1100.0, 700.0])];
        let second: Vec<B> = vec![(2, 0.9, [60.0, 90.0, 1200.0, 710.0])];
        let merged = merge_fallback_boxes(first, second, W, H);
        assert_eq!(merged[0].2, [100.0, 100.0, 1100.0, 700.0]);
    }

    #[test]
    fn a_neighbouring_car_is_never_paired() {
        // A big box and the 640 box of the car beside it: IoU far under the bar.
        let first: Vec<B> = vec![(2, 0.9, [0.0, 0.0, 4000.0, 1700.0])];
        let second: Vec<B> = vec![(2, 0.9, [3000.0, 0.0, 7000.0, 1700.0])];
        let merged = merge_fallback_boxes(first, second, W, H);
        assert_eq!(merged[0].2, [0.0, 0.0, 4000.0, 1700.0]);
    }

    #[test]
    fn no_partner_keeps_the_960_box() {
        let first: Vec<B> = vec![(2, 0.9, [0.0, 0.0, 4000.0, 1700.0])];
        let merged = merge_fallback_boxes(first, Vec::new(), W, H);
        assert_eq!(merged[0].2, [0.0, 0.0, 4000.0, 1700.0]);
    }

    #[test]
    fn the_label_does_not_have_to_agree() {
        // The 640 pass calls the same race car a truck: still one vehicle.
        let first: Vec<B> = vec![(2, 0.9, [2000.0, 0.0, 6000.0, 1700.0])];
        let second: Vec<B> = vec![(7, 0.8, [1300.0, 0.0, 6100.0, 1700.0])];
        let merged = merge_fallback_boxes(first, second, W, H);
        assert_eq!(merged[0].2, [1300.0, 0.0, 6100.0, 1700.0]);
        assert_eq!(merged[0].0, 2, "the 960 label stays");
    }

    #[test]
    fn people_are_never_stretched_or_used() {
        let first: Vec<B> = vec![
            (0, 0.9, [0.0, 0.0, 4000.0, 1700.0]),
            (2, 0.9, [0.0, 2000.0, 4000.0, 3700.0]),
        ];
        let second: Vec<B> = vec![
            (0, 0.9, [0.0, 0.0, 4800.0, 1700.0]),
            (0, 0.9, [0.0, 2000.0, 4800.0, 3700.0]),
        ];
        assert!(any_box_saturated(&first, W, H), "the car is saturated");
        assert!(!any_box_saturated(&first[..1], W, H), "a person never is");
        let merged = merge_fallback_boxes(first, second, W, H);
        assert_eq!(merged[0].2, [0.0, 0.0, 4000.0, 1700.0], "person untouched");
        assert_eq!(
            merged[1].2,
            [0.0, 2000.0, 4000.0, 3700.0],
            "no vehicle partner"
        );
    }

    #[test]
    fn one_second_box_serves_one_first_box() {
        // Two overlapping big boxes both resemble the one 640 box; the closer
        // takes it, the other stays as it was.
        let first: Vec<B> = vec![
            (2, 0.93, [2000.0, 0.0, 6000.0, 1700.0]),
            (2, 0.83, [1300.0, 0.0, 5300.0, 1700.0]),
        ];
        let second: Vec<B> = vec![(2, 0.96, [1275.0, 0.0, 6180.0, 1700.0])];
        let merged = merge_fallback_boxes(first, second, W, H);
        let wide = merged.iter().filter(|b| b.2[2] - b.2[0] > 4800.0).count();
        assert_eq!(wide, 1, "{merged:?}");
    }

    #[test]
    fn the_second_look_runs_only_when_wanted_and_never_fails_the_frame() {
        let frame = Rgb::new(64, 64, vec![0; 64 * 64 * 3]);
        let big: Vec<B> = vec![(2, 0.9, [0.0, 0.0, 40.0, 40.0])];
        let small: Vec<B> = vec![(2, 0.9, [0.0, 0.0, 2.0, 2.0])];
        let panics = |_| -> Result<Vec<B>, String> { panic!("no second look wanted") };
        assert_eq!(
            refine_with_fallback(big.clone(), &frame, false, panics),
            big
        );
        assert_eq!(
            refine_with_fallback(small.clone(), &frame, true, panics),
            small
        );
        let fails = |_| Err("session".to_string());
        assert_eq!(refine_with_fallback(big.clone(), &frame, true, fails), big);
        let wider = |_| Ok(vec![(2usize, 0.9f32, [0.0, 0.0, 60.0, 40.0])]);
        let merged = refine_with_fallback(big, &frame, true, wider);
        assert_eq!(merged[0].2, [0.0, 0.0, 60.0, 40.0]);
    }
    /// Raw YOLO output `[1, 84, anchors]`, as `decode` reads it.
    fn raw_output(anchors: usize, boxes: &[(usize, f32, [f32; 4])]) -> Vec<f32> {
        let mut raw = vec![0.0; 84 * anchors];
        for (a, (class, conf, [cx, cy, w, h])) in boxes.iter().enumerate() {
            raw[a] = *cx;
            raw[anchors + a] = *cy;
            raw[2 * anchors + a] = *w;
            raw[3 * anchors + a] = *h;
            raw[(4 + class) * anchors + a] = *conf;
        }
        raw
    }

    #[test]
    fn a_car_filling_the_frame_is_not_lost_below_the_confidence_bar() {
        // A 3:2 frame letterboxed into a 960-wide input.
        let input = Letterboxed {
            tensor: Vec::new(),
            width: 960,
            height: 672,
            gain: 1.0,
            pad: (0.0, 16.0),
            frame: (960, 640),
        };
        let options = DetectOptions {
            conf: 0.55,
            iou: 0.7,
            classes: vec![2],
            ..Default::default()
        };
        // The 240Z: most of the frame, 0.32 confidence. The distant car: small,
        // the same confidence, and still not a subject.
        let big = [700.0f32, 400.0f32];
        let small = [50.0f32, 40.0f32];
        let raw = raw_output(
            2,
            &[
                (2, 0.32, [480.0, 336.0, big[0], big[1]]),
                (2, 0.32, [100.0, 100.0, small[0], small[1]]),
            ],
        );
        let kept = decode(&raw, 2, &input, &options);
        assert_eq!(kept.len(), 1, "only the dominant car survives");
        assert_eq!(kept[0].0, 2);
        assert!((kept[0].1 - 0.32).abs() < 1e-6);

        // Without the dominant share the same box is dropped as before.
        let mut narrow = input;
        narrow.width = 3840;
        narrow.height = 2688;
        let tiny = decode(&raw, 2, &narrow, &options);
        assert!(
            tiny.is_empty(),
            "a small low-confidence box is still clutter"
        );
    }

    #[test]
    fn animals_are_named_not_called_vehicles() {
        for id in ANIMALS {
            assert_ne!(class_name(id), "vehicle", "COCO {id} is an animal");
        }
        assert_eq!(class_name(19), "cow");
        assert_eq!(class_name(17), "horse");
        assert_eq!(class_name(0), "person");
        assert_eq!(class_name(2), "car");
        assert_eq!(class_name(32), "sports ball");
        assert_eq!(
            class_name(70),
            "vehicle",
            "an unnamed class still reads as a vehicle"
        );
    }
}
