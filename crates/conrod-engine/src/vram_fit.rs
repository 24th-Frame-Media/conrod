//! Can the decision model and the vision model share this card?
//!
//! Identify always runs its GPU stages one after the other (review decision D2:
//! the Decision stage finishes every frame and burst, then Vision reads every
//! subject). The fit check only decides whether the two models may be resident
//! at the same time:
//!
//! - both fit: the album's seats shape the workers inside each stage;
//! - only one fits: the stages run serially by stage, each model released before
//!   the next loads (the plan's §5 fallback). The user may still raise seats;
//!   the fallback engages on the fit check alone.
//!
//! Estimates are deliberately conservative: documented file sizes plus a
//! context/compute allowance, raised by the real files when they are on disk.
//! A card that "fits" on paper can still spill, so the numbers err toward
//! serial.

use conrod_core::model_size::{ModelSize, SizedModel};
use conrod_core::models;
use conrod_core::packs::{self, VisionPack};
use conrod_core::profile::ShootPreset;
use conrod_core::settings::Settings;
use conrod_decider::gating::GIB;
use conrod_decider::vram;
use serde_json::{json, Value};

/// The decision model (Conrod Decider): 2.17 GB weights, 0.82 GB projector, KV
/// and compute buffers. Measured 3.96 GiB resident on an RX 6700 XT (Vulkan/RADV).
pub const DECIDER_2B_BYTES: u64 = 4 * GIB;
/// The decision model's Smaller build: 1.36 GB weights, 0.45 GB 8-bit
/// projector. Measured 3.04 GiB resident.
pub const DECIDER_SMALL_BYTES: u64 = 304 * GIB / 100;
/// qwen3-vl:8b Q4_K_M plus its projector, with `num_ctx` 8192.
pub const VISION_BYTES: u64 = 6 * GIB;
/// The spotter (Qwen3-VL-2B fine-tune, Q8_0 + F16 projector) behind the
/// built-in vision server with the app's launch flags: 3.36 GiB resident
/// measured on an RX 6700 XT (Vulkan/RADV).
pub const SPOTTER_BYTES: u64 = 35 * GIB / 10;
/// Room a loaded model needs beyond its files: the KV cache and compute buffers.
const CONTEXT_ALLOWANCE: u64 = 4 * GIB / 10;

/// How the two identify model stages treat the card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Both models can be resident; the stages still run in order.
    Concurrent,
    /// One model at a time: each stage finishes its work and releases the card.
    Serial,
}

impl Mode {
    pub fn word(self) -> &'static str {
        match self {
            Mode::Concurrent => "concurrent",
            Mode::Serial => "serial",
        }
    }
}

/// One fit check: what is on the card and what identify would ask of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fit {
    /// Dedicated video memory of the card, bytes (`0` when none was found).
    pub card_bytes: u64,
    /// What the decision model needs, `0` when it is off or not wanted.
    pub decision_bytes: u64,
    /// What the local vision model needs, `0` when vision is off or not local.
    pub vision_bytes: u64,
    /// Both models can be resident; the stages still run in order.
    pub fits_both: bool,
    /// The card can hold the local vision model (`true` when none is wanted).
    pub vision_fits: bool,
    /// The card can hold the decision model (`true` when none is wanted).
    pub decision_fits: bool,
    pub mode: Mode,
}

impl Fit {
    /// Both models run on this machine: the seats preference applies.
    pub fn both_local(&self) -> bool {
        self.decision_bytes > 0 && self.vision_bytes > 0
    }

    /// The wire shape the settings/bootstrap snapshot carries (B5 renders it).
    pub fn json(&self) -> Value {
        json!({
            "cardBytes": self.card_bytes,
            "decisionBytes": self.decision_bytes,
            "visionBytes": self.vision_bytes,
            "fitsBoth": self.fits_both,
            "visionFits": self.vision_fits,
            "decisionFits": self.decision_fits,
            "mode": self.mode.word(),
        })
    }
}

/// The check itself, from numbers only (testable without a GPU).
pub fn fit(card_bytes: u64, decision_bytes: u64, vision_bytes: u64) -> Fit {
    let both = decision_bytes > 0 && vision_bytes > 0;
    let fits_both =
        !both || (card_bytes > 0 && decision_bytes.saturating_add(vision_bytes) <= card_bytes);
    // A model that is not wanted (zero bytes) always fits. A wanted one needs a
    // usable card and room for its whole footprint; a card of 0 is no card.
    let fits_one = |bytes: u64| bytes == 0 || (card_bytes > 0 && bytes <= card_bytes);
    Fit {
        card_bytes,
        decision_bytes,
        vision_bytes,
        fits_both,
        vision_fits: fits_one(vision_bytes),
        decision_fits: fits_one(decision_bytes),
        mode: if both && !fits_both {
            Mode::Serial
        } else {
            Mode::Concurrent
        },
    }
}

/// The footprint of the decision model in the size it uses: its files plus
/// the context allowance, never less than that size's measured footprint.
pub fn decider_bytes() -> u64 {
    let size = crate::decider::service().size();
    let variant = SizedModel::Decider.variant(size);
    let files = models::variant_files(variant).and_then(|(weights, mmproj)| {
        let weights = std::fs::metadata(weights).ok()?.len();
        let mmproj = std::fs::metadata(mmproj).ok()?.len();
        Some(weights.saturating_add(mmproj))
    });
    decider_bytes_for(size, files)
}

/// [`decider_bytes`] from numbers: one size, and its files' bytes when they
/// are on disk.
pub fn decider_bytes_for(size: ModelSize, files: Option<u64>) -> u64 {
    let floor = match size {
        ModelSize::Best => DECIDER_2B_BYTES,
        ModelSize::Small => DECIDER_SMALL_BYTES,
    };
    match files {
        Some(bytes) => bytes.saturating_add(CONTEXT_ALLOWANCE).max(floor),
        None => floor,
    }
}

/// The vision service identify would call when it runs on this machine.
/// `None` for cloud, a remote or LAN Ollama server, or vision turned off: those
/// never compete for this card.
pub fn local_vision(settings: &Settings) -> Option<(String, String)> {
    if !settings.use_vlm {
        return None;
    }
    let local = |provider: &str, host: &str, model: &str| {
        if provider.eq_ignore_ascii_case("builtin") {
            let label = if model.trim().is_empty() {
                "conrod-spotter-2b"
            } else {
                model.trim()
            };
            return Some(("builtin".to_string(), label.to_string()));
        }
        let host = if host.trim().is_empty() {
            conrod_core::settings::DEFAULT_VLM_HOST
        } else {
            host.trim()
        };
        (provider.eq_ignore_ascii_case("ollama") && conrod_io::vlm::is_loopback_host(host))
            .then(|| (host.trim_end_matches('/').to_string(), model.to_string()))
    };
    if !settings.vlm_services.is_empty() {
        // Every enabled service can receive calls (failover / round-robin), so
        // any enabled loopback Ollama counts toward this card's VRAM even when
        // placed behind a cloud service. Every configured service off means
        // nothing is asked (no fallback to legacy single-provider fields).
        settings
            .vlm_services
            .iter()
            .filter(|s| s.enabled)
            .find_map(|s| local(&s.provider, &s.host, &s.model))
    } else {
        local(
            &settings.vlm_provider,
            &settings.vlm_host,
            &settings.vlm_model,
        )
    }
}

/// What the built-in vision server holds for `pack`: a developer override's
/// real file size when set, else the pack's measured footprint (for the
/// Spotter, the size in use).
pub fn builtin_vision_bytes_for(pack: &VisionPack) -> u64 {
    if let Some(model) = models::vlm_override().and_then(|o| o.model) {
        let mmproj = models::vlm_override().and_then(|o| o.mmproj);
        let weights = std::fs::metadata(&model).map(|m| m.len()).unwrap_or(0);
        let projector = mmproj
            .and_then(|p| std::fs::metadata(p).ok())
            .map(|m| m.len())
            .unwrap_or(0);
        return weights + projector;
    }
    models::pack_vram(pack)
}

/// What the built-in vision server holds for today's default pack (the shim's
/// choice: vehicles when installed, else stock). Call sites with an album must
/// use [`plan_for`].
pub fn builtin_vision_bytes() -> u64 {
    let pack = packs::default_for_with("auto", models::pack_installed);
    builtin_vision_bytes_for(pack)
}

/// The live fit check for these settings, with the reader this album's shoot
/// type resolves to.
pub fn plan(settings: &Settings) -> Fit {
    plan_for(settings, ShootPreset::parse(&settings.scan_profile))
}

/// [`plan`] for an explicit shoot preset: reserve the pack the next run will
/// actually read with, not always the vehicles reader.
pub fn plan_for(settings: &Settings, preset: ShootPreset) -> Fit {
    plan_for_with(
        settings,
        preset,
        models::pack_installed,
        vram::query().map_or(0, |gpu| gpu.total),
    )
}

fn plan_for_with(
    settings: &Settings,
    preset: ShootPreset,
    installed: impl Fn(&VisionPack) -> bool,
    card_bytes: u64,
) -> Fit {
    let decision_bytes = if !crate::decider::wants_decider(settings) {
        0
    } else {
        decider_bytes()
    };
    let choice = packs::choose_with(settings, preset, &installed);
    let vision_bytes = match local_vision(settings) {
        Some((provider, _)) if provider == "builtin" => {
            if choice.reads_locally() {
                builtin_vision_bytes_for(choice.pack)
            } else {
                0
            }
        }
        Some(_) => VISION_BYTES,
        None => 0,
    };
    fit(card_bytes, decision_bytes, vision_bytes)
}

/// The settings/bootstrap snapshot's `identifyVram` object.
pub fn snapshot(settings: &Settings) -> Value {
    plan(settings).json()
}

/// Whether the moments stage may fall back to the same local vision service the
/// naming stage uses. A cloud judge, an in-process decision model, or moments
/// turned off never competes with naming for the card.
pub fn moments_uses_local_vision(settings: &Settings) -> bool {
    settings.use_vlm
        && settings.identify_decision
        && settings.moments_vlm_fallback
        && settings.lanes().moments_detect
        && local_vision(settings).is_some()
}

/// Whether the moments VLM and the naming VLM share one graphics card. When they
/// do, the stages run one after the other even if the decider and naming models
/// would fit together: the moments model is an additional resident the fit check
/// does not count.
pub fn moments_share_card(settings: &Settings) -> bool {
    moments_uses_local_vision(settings)
}

/// The mode the GPU stages actually use. A shared moments/naming card is always
/// serial, the same rule [`Mode::Serial`] applies between the decider and naming.
pub fn effective_gpu_mode(mode: Mode, moments_share_card: bool) -> Mode {
    if moments_share_card {
        Mode::Serial
    } else {
        mode
    }
}

/// Whether `needed` bytes fit in the card's current free space. Pure: the caller
/// reads the card.
pub fn has_room(free_bytes: u64, needed_bytes: u64) -> bool {
    free_bytes >= needed_bytes
}

/// Wait, bounded, for the card to free room for the next model. An unload is a
/// hint to Ollama and the built-in server; this never waits forever and never
/// fails a run when the card stays busy: the stages simply take turns.
pub fn wait_for_card_room(needed_bytes: u64, timeout: std::time::Duration) -> bool {
    if needed_bytes == 0 {
        return true;
    }
    let start = std::time::Instant::now();
    loop {
        if let Some(gpu) = vram::query() {
            if has_room(gpu.free, needed_bytes) {
                return true;
            }
        }
        if start.elapsed() >= timeout {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// Workers inside each identify model stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seats {
    pub decision: usize,
    pub vision: usize,
}

/// The stage worker counts for a known both-local answer. The seats only apply
/// when both models run on this machine; otherwise today's identify count
/// shapes both stages, exactly as before the split.
pub fn seats_for(settings: &Settings, both_local: bool) -> Seats {
    if both_local {
        Seats {
            decision: settings.identify_decision_worker_count().max(1) as usize,
            vision: settings.identify_vision_worker_count().max(1) as usize,
        }
    } else {
        let workers = settings.identify_worker_count().max(1) as usize;
        Seats {
            decision: workers,
            vision: workers,
        }
    }
}

/// The live seats for these settings.
pub fn seats(settings: &Settings) -> Seats {
    seats_for(settings, plan(settings).both_local())
}

/// Runs the identify stages in order: Decision finishes every unit, then on a
/// serial card `handoff` releases the decision model and vision cache, then
/// Vision loads and reads every subject. Propagates a Decision error without
/// touching `handoff` or `vision`, and returns `Ok((d, None))` when `stop` is
/// set before or during Decision (or during a Serial handoff).
pub(crate) fn try_run_in_order<D, V, E>(
    mode: Mode,
    stop: &std::sync::atomic::AtomicBool,
    decision: impl FnOnce() -> Result<D, E>,
    handoff: impl FnOnce(),
    vision: impl FnOnce() -> Result<V, E>,
) -> Result<(D, Option<V>), E> {
    let d = decision()?;
    if stop.load(std::sync::atomic::Ordering::Relaxed) {
        return Ok((d, None));
    }
    if mode == Mode::Serial {
        handoff();
    }
    if stop.load(std::sync::atomic::Ordering::Relaxed) {
        return Ok((d, None));
    }
    let v = vision()?;
    Ok((d, Some(v)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use conrod_core::settings::VlmService;

    /// A decision footprint larger than the real one, to exercise the serial fallback.
    const BIG_DECIDER_BYTES: u64 = 48 * GIB / 10;

    #[test]
    fn both_models_fit_exactly_when_their_sizes_reach_the_card() {
        let card = 16 * GIB;
        let fits = fit(card, 5 * GIB, 6 * GIB);
        assert!(fits.fits_both);
        assert_eq!(fits.mode, Mode::Concurrent);
        assert!(fits.both_local());

        // One gigabyte short is the serial fallback, not a blocked run.
        let serial = fit(8 * GIB, BIG_DECIDER_BYTES, VISION_BYTES);
        assert!(!serial.fits_both);
        assert_eq!(serial.mode, Mode::Serial);
        assert!(serial.both_local());
    }

    #[test]
    fn the_decider_footprint_clears_the_gate_requirement() {
        // Without its files on disk the documented size stands, and it clears
        // the gate's own requirement (no model is chosen that cannot load).
        // The Best floor, not decider_bytes(): that one follows this host's
        // settings and free VRAM, which made the test pass or fail by machine.
        const { assert!(DECIDER_2B_BYTES <= conrod_decider::gating::VRAM_NEEDED) };
        let bytes = decider_bytes_for(ModelSize::Best, None);
        assert!(bytes >= DECIDER_2B_BYTES);
    }

    #[test]
    fn the_fit_uses_the_size_in_use_for_both_models() {
        // Each size's footprint, floor first, real files when larger.
        assert_eq!(decider_bytes_for(ModelSize::Best, None), DECIDER_2B_BYTES);
        assert_eq!(
            decider_bytes_for(ModelSize::Small, None),
            DECIDER_SMALL_BYTES
        );
        let big = 5 * GIB;
        let got = decider_bytes_for(ModelSize::Small, Some(big));
        assert_eq!(got, big + CONTEXT_ALLOWANCE);
        const { assert!(DECIDER_SMALL_BYTES < DECIDER_2B_BYTES) };
        use conrod_decider::gating::VRAM_NEEDED_SMALL;
        const { assert!(DECIDER_SMALL_BYTES <= VRAM_NEEDED_SMALL) };
        // A 6 GiB card: both Best models do not fit together, both Smaller do.
        let spotter = |size| SizedModel::Spotter.variant(size).vram_bytes;
        let best = fit(6 * GIB, DECIDER_2B_BYTES, spotter(ModelSize::Best));
        assert!(!best.fits_both);
        assert_eq!(best.mode, Mode::Serial);
        let small = fit(6 * GIB, DECIDER_SMALL_BYTES, spotter(ModelSize::Small));
        assert!(small.fits_both);
        assert_eq!(small.mode, Mode::Concurrent);
        // A 3 GiB card holds the Smaller Spotter alone, never the Best one.
        assert!(fit(3 * GIB, 0, spotter(ModelSize::Small)).vision_fits);
        assert!(!fit(3 * GIB, 0, spotter(ModelSize::Best)).vision_fits);
        // The Best Spotter is the pack's figure.
        let vehicles = packs::pack_for_id("vehicles").unwrap();
        assert_eq!(spotter(ModelSize::Best), vehicles.vram_bytes);
        assert_eq!(spotter(ModelSize::Best), SPOTTER_BYTES);
    }

    #[test]
    fn the_spotter_is_lighter_than_the_stock_vision_model() {
        const { assert!(SPOTTER_BYTES < VISION_BYTES) };
        // Spotter + the 2B decider is what was measured co-resident (9.0 GiB peak
        // with ~1.7 GiB already used by the desktop); it fits a 12 GiB card.
        assert!(fit(12 * GIB, DECIDER_2B_BYTES, SPOTTER_BYTES).fits_both);
    }

    #[test]
    fn only_one_local_model_is_never_a_fit_both_failure() {
        let fits = fit(0, 0, VISION_BYTES);
        assert!(fits.fits_both, "nothing competes with vision");
        assert!(
            !fits.vision_fits,
            "but with no usable card the reader still needs more memory"
        );
        assert_eq!(fits.mode, Mode::Concurrent);
        assert!(!fits.both_local());
        let cloud_only = fit(4 * GIB, BIG_DECIDER_BYTES, 0);
        assert!(cloud_only.fits_both);
        assert!(
            !cloud_only.decision_fits,
            "a 4.8 GB footprint does not fit 4 GiB"
        );
        assert_eq!(cloud_only.mode, Mode::Concurrent);
    }

    #[test]
    fn a_card_with_no_room_for_both_says_serial_with_real_numbers() {
        let card = 8 * GIB;
        let serial = fit(card, BIG_DECIDER_BYTES, VISION_BYTES);
        assert_eq!(serial.card_bytes, card);
        assert_eq!(serial.decision_bytes, BIG_DECIDER_BYTES);
        assert!(
            !serial.fits_both,
            "4.8 GB + 6 GB does not fit a card that reports 8 GiB"
        );
        let wire = serial.json();
        assert_eq!(wire["cardBytes"], json!(card));
        assert_eq!(wire["decisionBytes"], json!(BIG_DECIDER_BYTES));
        assert_eq!(wire["visionBytes"], json!(VISION_BYTES));
        assert_eq!(wire["fitsBoth"], json!(false));
        // Each model fits on its own on this card; they only fail together,
        // which is what makes the pair serial.
        assert_eq!(wire["visionFits"], json!(true));
        assert_eq!(wire["decisionFits"], json!(true));
        assert_eq!(wire["mode"], json!("serial"));
    }

    #[test]
    fn the_contract_field_always_carries_the_seven_keys() {
        let wire = fit(12 * GIB, DECIDER_2B_BYTES, VISION_BYTES).json();
        for key in [
            "cardBytes",
            "decisionBytes",
            "visionBytes",
            "fitsBoth",
            "visionFits",
            "decisionFits",
            "mode",
        ] {
            assert!(wire.get(key).is_some(), "missing {key}: {wire}");
        }
        assert_eq!(wire.as_object().unwrap().len(), 7);
        assert_eq!(wire["mode"], json!("concurrent"));
    }

    #[test]
    fn no_card_fails_both_per_model_fits_when_the_models_are_wanted() {
        let fits = fit(0, DECIDER_2B_BYTES, SPOTTER_BYTES);
        assert!(!fits.vision_fits, "a wanted reader needs a usable card");
        assert!(
            !fits.decision_fits,
            "a wanted decision model needs a usable card"
        );
        assert!(!fits.fits_both);
        assert_eq!(fits.mode, Mode::Serial);
    }

    #[test]
    fn a_small_card_fails_both_per_model_fits() {
        let fits = fit(2 * GIB, DECIDER_2B_BYTES, SPOTTER_BYTES);
        assert!(!fits.vision_fits, "3.5 GiB does not fit a 2 GiB card");
        assert!(!fits.decision_fits, "4 GiB does not fit a 2 GiB card");
        assert!(!fits.fits_both);
        assert_eq!(fits.mode, Mode::Serial);
    }

    #[test]
    fn a_card_that_fits_the_reader_alone_still_fails_fit_both() {
        let fits = fit(4 * GIB, DECIDER_2B_BYTES, SPOTTER_BYTES);
        assert!(fits.vision_fits, "the reader fits");
        assert!(fits.decision_fits, "the decision model fits");
        assert!(!fits.fits_both, "but the two together do not");
        assert_eq!(fits.mode, Mode::Serial);
    }

    #[test]
    fn a_card_that_fits_everything_passes_both_per_model_fits() {
        let fits = fit(12 * GIB, DECIDER_2B_BYTES, SPOTTER_BYTES);
        assert!(fits.vision_fits);
        assert!(fits.decision_fits);
        assert!(fits.fits_both);
        assert_eq!(fits.mode, Mode::Concurrent);
    }

    #[test]
    fn nothing_wanted_fits_even_with_no_card() {
        let fits = fit(0, 0, 0);
        assert!(fits.vision_fits, "no reader is wanted");
        assert!(fits.decision_fits, "no decision model is wanted");
        assert!(fits.fits_both);
        assert_eq!(fits.mode, Mode::Concurrent);
    }

    #[test]
    fn seats_apply_only_when_both_models_are_local_and_stay_within_the_cap() {
        let settings = Settings {
            analysis_workers: 3,
            identify_vision_workers: 2,
            identify_decision_workers: 1,
            ..Settings::default()
        };
        let both = seats_for(&settings, true);
        assert_eq!(
            both,
            Seats {
                decision: 1,
                vision: 2
            }
        );
        // A cloud vision service (or one model only) keeps today's count.
        let one = seats_for(&settings, false);
        assert_eq!(
            one,
            Seats {
                decision: 3,
                vision: 3
            }
        );
        // Nonsense and oversized seats clamp to the identify cap.
        let capped = Settings {
            identify_vision_workers: 40,
            identify_decision_workers: 0,
            ..settings
        };
        let seats = seats_for(&capped, true);
        assert_eq!(
            seats.vision,
            conrod_core::settings::worker_caps().identify as usize
        );
        assert_eq!(seats.decision, 3, "unset follows the identify count");
    }

    #[test]
    fn a_local_plain_http_ollama_service_is_local_and_a_cloud_one_is_not() {
        let mut settings = Settings {
            use_vlm: true,
            vlm_services: vec![VlmService {
                id: "local".into(),
                provider: "ollama".into(),
                model: "qwen3-vl:8b".into(),
                host: "http://127.0.0.1:11434".into(),
                enabled: true,
                ..VlmService::default()
            }],
            ..Settings::default()
        };
        assert_eq!(
            local_vision(&settings),
            Some(("http://127.0.0.1:11434".into(), "qwen3-vl:8b".into()))
        );
        settings.vlm_services[0].host = "https://box.example:11434".into();
        assert_eq!(local_vision(&settings), None, "a remote host is not local");
        settings.vlm_services[0].provider = "openrouter".into();
        assert_eq!(local_vision(&settings), None, "cloud vision is not local");
        // Vision off means nothing competes for the card.
        settings.vlm_services[0].provider = "ollama".into();
        settings.vlm_services[0].host = "http://127.0.0.1:11434".into();
        settings.use_vlm = false;
        assert_eq!(local_vision(&settings), None);
    }

    #[test]
    fn serial_order_finishes_every_decision_unit_before_the_vision_model_loads() {
        use std::sync::atomic::AtomicBool;

        let stop = AtomicBool::new(false);
        let log = std::cell::RefCell::new(Vec::new());
        let (decided, read) = try_run_in_order::<_, _, ()>(
            Mode::Serial,
            &stop,
            || {
                for frame in 0..4 {
                    log.borrow_mut().push(format!("decision:{frame}"));
                }
                Ok(4usize)
            },
            || {
                // The handoff: the decider goes first, then the vision host's
                // cached model, so the vision model loads onto an empty card.
                log.borrow_mut().push("unload-decider".into());
                log.borrow_mut().push("release-vision".into());
            },
            || {
                log.borrow_mut().push("vision-model-loads".into());
                for frame in 0..4 {
                    log.borrow_mut().push(format!("vision:{frame}"));
                }
                Ok(4usize)
            },
        )
        .unwrap();
        assert_eq!((decided, read), (4, Some(4)));
        let log = log.borrow();
        let unload = log.iter().position(|e| e == "unload-decider").unwrap();
        assert!(
            log[..unload].iter().all(|e| e.starts_with("decision:")),
            "every frame went through the first model: {log:?}"
        );
        assert_eq!(log[unload + 1], "release-vision");
        assert_eq!(log[unload + 2], "vision-model-loads");
        assert!(
            log[unload + 3..].iter().all(|e| e.starts_with("vision:")),
            "the second model only starts after the handoff: {log:?}"
        );
        // A card that holds both skips the handoff but keeps the order.
        let concurrent = std::cell::RefCell::new(Vec::new());
        try_run_in_order::<_, _, ()>(
            Mode::Concurrent,
            &stop,
            || {
                concurrent.borrow_mut().push("decision");
                Ok(())
            },
            || concurrent.borrow_mut().push("handoff"),
            || {
                concurrent.borrow_mut().push("vision");
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(*concurrent.borrow(), ["decision", "vision"]);
    }

    #[test]
    fn lan_ollama_is_not_local_vision_and_loopback_behind_cloud_is() {
        let lan_only = Settings {
            use_vlm: true,
            vlm_services: vec![VlmService {
                id: "lan".into(),
                provider: "ollama".into(),
                model: "qwen3-vl:8b".into(),
                host: "http://192.168.1.50:11434".into(),
                enabled: true,
                ..VlmService::default()
            }],
            ..Settings::default()
        };
        assert_eq!(
            local_vision(&lan_only),
            None,
            "an Ollama server on a separate LAN machine does not compete for this PC's VRAM"
        );

        let cloud_then_local = Settings {
            use_vlm: true,
            vlm_services: vec![
                VlmService {
                    id: "cloud".into(),
                    provider: "openrouter".into(),
                    model: "qwen/qwen3-vl".into(),
                    enabled: true,
                    ..VlmService::default()
                },
                VlmService {
                    id: "local".into(),
                    provider: "ollama".into(),
                    model: "qwen3-vl:8b".into(),
                    host: "http://127.0.0.1:11434/".into(),
                    enabled: true,
                    ..VlmService::default()
                },
            ],
            ..Settings::default()
        };
        assert_eq!(
            local_vision(&cloud_then_local),
            Some(("http://127.0.0.1:11434".into(), "qwen3-vl:8b".into())),
            "a loopback Ollama behind an enabled cloud service still counts toward local VRAM"
        );
    }

    #[test]
    fn try_run_in_order_short_circuits_on_decision_error_and_stop() {
        use std::sync::atomic::{AtomicBool, Ordering};

        // (a) Decision error skips both handoff and vision.
        let stop = AtomicBool::new(false);
        let log = std::cell::RefCell::new(Vec::new());
        let res: Result<(usize, Option<usize>), &'static str> = try_run_in_order(
            Mode::Serial,
            &stop,
            || {
                log.borrow_mut().push("decision");
                Err("boom")
            },
            || log.borrow_mut().push("handoff"),
            || {
                log.borrow_mut().push("vision");
                Ok(2)
            },
        );
        assert_eq!(res, Err("boom"));
        assert_eq!(*log.borrow(), ["decision"]);

        // (b1) Stop already set before decision finishes skips handoff and vision.
        let stop_before = AtomicBool::new(true);
        let log = std::cell::RefCell::new(Vec::new());
        let res: Result<(usize, Option<usize>), &'static str> = try_run_in_order(
            Mode::Serial,
            &stop_before,
            || {
                log.borrow_mut().push("decision");
                Ok(1)
            },
            || log.borrow_mut().push("handoff"),
            || {
                log.borrow_mut().push("vision");
                Ok(2)
            },
        );
        assert_eq!(res, Ok((1, None)));
        assert_eq!(*log.borrow(), ["decision"]);

        // (b2) Stop set during decision skips handoff and vision.
        let stop_during = AtomicBool::new(false);
        let log = std::cell::RefCell::new(Vec::new());
        let res: Result<(usize, Option<usize>), &'static str> = try_run_in_order(
            Mode::Serial,
            &stop_during,
            || {
                log.borrow_mut().push("decision");
                stop_during.store(true, Ordering::Relaxed);
                Ok(3)
            },
            || log.borrow_mut().push("handoff"),
            || {
                log.borrow_mut().push("vision");
                Ok(4)
            },
        );
        assert_eq!(res, Ok((3, None)));
        assert_eq!(*log.borrow(), ["decision"]);

        // Normal serial execution runs all three in order and returns Some(v).
        let go = AtomicBool::new(false);
        let log = std::cell::RefCell::new(Vec::new());
        let res: Result<(usize, Option<usize>), &'static str> = try_run_in_order(
            Mode::Serial,
            &go,
            || {
                log.borrow_mut().push("decision");
                Ok(5)
            },
            || log.borrow_mut().push("handoff"),
            || {
                log.borrow_mut().push("vision");
                Ok(6)
            },
        );
        assert_eq!(res, Ok((5, Some(6))));
        assert_eq!(*log.borrow(), ["decision", "handoff", "vision"]);
    }

    #[test]
    fn the_fit_reserves_the_pack_the_shoot_type_will_use_at_every_card_size() {
        let _best_size = crate::testkit::PinBestSize::new();
        let settings = Settings {
            use_vlm: true,
            use_decider: false,
            vlm_services: vec![VlmService {
                id: "vlm-builtin".into(),
                provider: "builtin".into(),
                enabled: true,
                ..VlmService::default()
            }],
            ..Settings::default()
        };
        let installed = |pack: &VisionPack| matches!(pack.id, "vehicles" | "stock");
        let vehicles = packs::pack_for_id("vehicles").unwrap();
        let stock = packs::pack_for_id("stock").unwrap();
        // An override turns the portraits type back on: it then wants the
        // general reader, which is not installed, so the stock pair reads.
        let mut with_portraits = settings.clone();
        with_portraits
            .preset_overrides
            .insert("portrait".into(), true);
        for gib in [8u64, 12, 24] {
            let motorsport =
                plan_for_with(&settings, ShootPreset::Motorsport, installed, gib * GIB);
            assert_eq!(
                motorsport.vision_bytes, SPOTTER_BYTES,
                "a motorsport album reserves the vehicles reader at {gib} GiB"
            );
            assert_eq!(motorsport.vision_bytes, vehicles.vram_bytes);
            // A disabled type is not offered, so its plan reserves the enabled
            // fallback's reader, never the stock pair.
            let portrait = plan_for_with(&settings, ShootPreset::Portrait, installed, gib * GIB);
            assert_eq!(
                portrait.vision_bytes, SPOTTER_BYTES,
                "a disabled portraits type plans the fallback's reader at {gib} GiB"
            );
            let portrait =
                plan_for_with(&with_portraits, ShootPreset::Portrait, installed, gib * GIB);
            assert_eq!(
                portrait.vision_bytes, VISION_BYTES,
                "a re-enabled portraits album falls back to the stock pair at {gib} GiB"
            );
            assert_eq!(portrait.vision_bytes, stock.vram_bytes);
        }
        // Nothing installed and no online helper: no local reader to reserve.
        let none = plan_for_with(&settings, ShootPreset::Portrait, |_| false, 12 * GIB);
        assert_eq!(none.vision_bytes, 0);
    }

    #[test]
    fn builtin_vision_counts_as_local_and_triggers_serial_on_small_cards() {
        let settings = Settings {
            use_vlm: true,
            vlm_services: vec![VlmService {
                id: "vlm-builtin".into(),
                provider: "builtin".into(),
                model: "qwen3-vl:8b".into(),
                enabled: true,
                ..VlmService::default()
            }],
            ..Settings::default()
        };
        let found = local_vision(&settings);
        assert_eq!(
            found,
            Some(("builtin".to_string(), "qwen3-vl:8b".to_string())),
            "built-in Qwen3-VL competes for this machine's GPU"
        );
        let serial = fit(8 * GIB, BIG_DECIDER_BYTES, VISION_BYTES);
        assert_eq!(serial.mode, Mode::Serial);
    }

    #[test]
    fn a_local_moments_vlm_and_naming_model_always_take_turns() {
        let local = Settings {
            use_vlm: true,
            identify_decision: true,
            moments_vlm_fallback: true,
            vlm_services: vec![VlmService {
                id: "local".into(),
                provider: "ollama".into(),
                model: "qwen3-vl:8b".into(),
                host: "http://127.0.0.1:11434".into(),
                enabled: true,
                ..VlmService::default()
            }],
            ..Settings::default()
        };
        assert!(moments_uses_local_vision(&local));
        assert!(moments_share_card(&local));
        assert_eq!(
            effective_gpu_mode(Mode::Concurrent, moments_share_card(&local)),
            Mode::Serial,
            "the two local vision models never load beside each other"
        );
        // Nothing shared: leave the decider/naming fit alone.
        assert_eq!(
            effective_gpu_mode(Mode::Concurrent, false),
            Mode::Concurrent
        );
        assert_eq!(effective_gpu_mode(Mode::Serial, false), Mode::Serial);

        // Moments off, or the VLM fallback off, or naming cloud/off: no second
        // resident on this card.
        let no_moments = Settings {
            identify_decision: false,
            ..local.clone()
        };
        assert!(!moments_share_card(&no_moments));
        let no_fallback = Settings {
            moments_vlm_fallback: false,
            ..local.clone()
        };
        assert!(!moments_share_card(&no_fallback));
        let cloud = Settings {
            vlm_services: vec![VlmService {
                id: "cloud".into(),
                provider: "openrouter".into(),
                model: "qwen/qwen3-vl".into(),
                enabled: true,
                ..VlmService::default()
            }],
            ..local.clone()
        };
        assert!(!moments_share_card(&cloud));
        let lan = Settings {
            vlm_services: vec![VlmService {
                id: "lan".into(),
                provider: "ollama".into(),
                model: "qwen3-vl:8b".into(),
                host: "http://192.168.1.50:11434".into(),
                enabled: true,
                ..VlmService::default()
            }],
            ..local.clone()
        };
        assert!(!moments_share_card(&lan));
        let off = Settings {
            use_vlm: false,
            ..local
        };
        assert!(!moments_share_card(&off));
    }

    #[test]
    fn the_card_room_wait_reads_free_bytes_not_a_lifetime_average() {
        assert!(has_room(4 * GIB, SPOTTER_BYTES));
        assert!(!has_room(GIB, SPOTTER_BYTES));
        assert!(has_room(0, 0), "nothing wanted needs no room");
    }
}
