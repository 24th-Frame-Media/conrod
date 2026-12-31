//! One vehicle crop in, everything readable off it out.
//!
//! Registration and roundel numbers are read first, a roundel beats
//! whole-crop OCR, a plate-shaped number is discarded, OCR and the vision
//! model are reconciled by `merge_number`, and the known-vehicle registry
//! only fills blanks. Two notable choices: the whole-crop OCR runs once and
//! feeds both the number and the visible text, and a reader that fails costs
//! only that reader's answer rather than the run (only a stopped or
//! misconfigured vision model ends it).

use conrod_core::analysis::{
    choose_race_number, corroborated, merge_number, NumberCandidate, OcrReading, VehicleAnalysis,
};
use conrod_core::entrylist::{self, Entry, EntryList, Lookup};
use conrod_core::fastpath;
use conrod_core::profile::ShootPreset;
use conrod_core::registry::{self, KnownVehicle};
use conrod_core::settings::Settings;
use conrod_io::settings::Settings as IoSettings;
use conrod_io::vlm::{self, VehicleDescription, VlmClient, VlmError};
use conrod_vision::imageops::Rgb;
use conrod_vision::{ocr, plates};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

/// The `number_source` a Roundel (v5) race-number read is stored under. It is
/// distinct from the legacy plate-crop `"roundel"` source, so a stored pass
/// can be told apart by reader (see [`OcrPass::from_stored_for_reader`]) and
/// the legacy PP-OCR reads keep their exact old acceptance rules.
pub(crate) const ROUNDEL_SOURCE: &str = "roundel-v5";

/// The readers one worker has loaded; a reader whose setting is off is `None`.
#[derive(Default)]
pub struct Readers {
    pub plates: Option<(plates::PlateDetector, plates::PlateReader)>,
    pub ocr: Option<Arc<ocr::Ocr>>,
    /// The Roundel race-number reader, shared (locked per read): loaded only
    /// when `number_reader` is "roundel" and numbers are read. `None` in that
    /// mode is reported per crop, never silently fallen back to PP-OCR.
    pub roundel: Option<Arc<Mutex<conrod_vision::roundel::RoundelReader>>>,
    /// Shared by every worker of the run: one rate limit, one refused count.
    pub vlm: Option<(Arc<VlmClient>, IoSettings)>,
}

/// What does not change between crops of one run.
pub struct Context<'a> {
    pub settings: &'a Settings,
    pub plates: &'a plates::PlateOptions,
    /// Plate registry, keyed by normalised plate; empty when it is switched off.
    pub known: &'a HashMap<String, KnownVehicle>,
    /// How often each number was already read in this frame's burst, so an
    /// equally prominent second panel can be settled by the burst's history.
    pub seen_numbers: &'a HashMap<String, u32>,
    /// The resolved shoot type's guidance, when the vision prompt should carry
    /// it (an `auto` album whose suggestion was accepted). `None` keeps the
    /// long-standing prompt for every album with a type of its own.
    pub prompt_context: Option<&'a str>,
}

pub struct Analysed {
    pub analysis: VehicleAnalysis,
    /// Readers that failed on this crop, for the status area's log.
    pub failures: Vec<String>,
    /// The number gates in the order they ran, for debugging a wrong number.
    pub trace: Vec<String>,
    /// The model's parsed reply, for the eval harness; null when it was not asked.
    pub vlm_reply: serde_json::Value,
    /// How many asks the model's answer took (a truncated reply is re-asked).
    pub vlm_attempts: u32,
    /// The exact question the vision model was asked; null when it was not asked.
    pub vlm_prompt: Option<String>,
    /// Make, model, team and driver as read, before the entry list filled
    /// them: [`stored_attributes`] keeps them as the alternative reading.
    pub read: serde_json::Map<String, serde_json::Value>,
    /// The entry list this crop was checked against, if there is one.
    pub entries: Option<Arc<EntryList>>,
    /// Whether the entry-list fast path was taken for this crop, and why or why
    /// not. `None` when there is no entry list or the model had nothing to do.
    pub fast_path: Option<FastPathReport>,
    /// Attributes this run stores beside the analysis (`number_reader`,
    /// `entry_group`, and the fast path's `fast_path` / `fast_path_why`); see
    /// [`stored_attributes`].
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// One crop's entry-list fast path: taken, or the reason the model was asked.
#[derive(Debug, Clone, PartialEq)]
pub struct FastPathReport {
    pub taken: bool,
    /// A stable word: `taken`, or a [`fastpath::Skip::code`].
    pub code: &'static str,
    pub detail: String,
}

/// The attributes to store for a finished reading: the analysis, reconciled
/// with the entry list (see `conrod_core::reconcile`) so the model's own make,
/// model, team and driver stay beside the entry's as `read_*`.
pub fn stored_attributes(
    read: &serde_json::Map<String, serde_json::Value>,
    extra: &serde_json::Map<String, serde_json::Value>,
    analysis: &VehicleAnalysis,
    list: Option<&EntryList>,
) -> serde_json::Map<String, serde_json::Value> {
    let mut attrs = match serde_json::to_value(analysis) {
        Ok(serde_json::Value::Object(map)) => map,
        _ => serde_json::Map::new(),
    };
    let Some(list) = list.filter(|l| !l.is_empty()) else {
        return attrs;
    };
    // Start from the read, so the reconcile pass saves it before replacing it.
    for (key, value) in read.iter().chain(extra) {
        attrs.insert(key.clone(), value.clone());
    }
    // The run's own group travels in `extra`.
    conrod_core::reconcile::reconcile(list, &mut attrs, analysis.race_number.as_deref(), None);
    attrs
}

/// The entry list the settings point at (an album's own, else the one the
/// photographer imported), loaded once per file change.
pub fn entries_for(s: &Settings) -> Option<Arc<EntryList>> {
    entry_list(&s.entry_list).0
}

pub fn analyze(
    crop: &Rgb,
    native: Option<&Rgb>,
    kind: &str,
    is_bike: bool,
    ctx: &Context,
    readers: &mut Readers,
) -> Result<Analysed, String> {
    analyze_with(crop, native, kind, is_bike, ctx, readers, None)
}

/// [`analyze`], with a callback for the vision prompt: it fires just before the
/// model is asked, so a live feed can show the question while the model thinks.
pub fn analyze_with(
    crop: &Rgb,
    native: Option<&Rgb>,
    kind: &str,
    is_bike: bool,
    ctx: &Context,
    readers: &mut Readers,
    on_prompt: Option<&dyn Fn(&str)>,
) -> Result<Analysed, String> {
    let pass = read_ocr(crop, native, kind, is_bike, ctx, readers)?;
    read_vision(crop, kind, is_bike, ctx, readers, pass, on_prompt)
}

/// What the OCR stage read off one subject: its plate, the number roundels and
/// whole-crop tokens behind that number, and the number candidate itself. The
/// vision stage merges these with the model's answer; a vision-off run keeps
/// them as the subject's reading.
#[derive(Debug, Clone, Default)]
pub struct OcrPass {
    /// The analysis so far: kind, plate, and the provisional number candidate.
    pub analysis: VehicleAnalysis,
    /// Number roundels the plate detector picked up, with their scores.
    pub roundels: Vec<(String, f64)>,
    /// Whole-crop OCR tokens: the number and the visible text both come from
    /// these.
    pub tokens: Vec<ocr::Token>,
    /// The number the crop itself gives, before the model is asked.
    pub ocr_reading: OcrReading,
    /// How that number (or its absence) came about, for the trace: which
    /// reader, its confidence, the threshold it abstained below, and whether
    /// the pass was stored by an earlier run.
    pub number_trace: Vec<String>,
    /// Readers that failed on this crop. A reader failure never ends the run.
    pub failures: Vec<String>,
}

impl OcrPass {
    /// The OCR fields a previous run stored, for a vision-only pass: the plate
    /// and provisional number survive, while the tokens that are not stored
    /// stay empty. Text corroboration degrades; the identity does not. Any
    /// stored number source from either reader is accepted; callers that know
    /// the reader in force use [`OcrPass::from_stored_for_reader`] instead.
    pub fn from_stored(analysis: VehicleAnalysis) -> OcrPass {
        Self::from_stored_inner(analysis, &|_| true)
    }

    /// [`OcrPass::from_stored`] for a run whose `number_reader` is known: a
    /// stored race number counts only when the reader that wrote it is the
    /// reader in force (`roundel-v5` for Roundel; `ocr`/`roundel` for the
    /// legacy PP-OCR), so switching readers and resuming re-reads the number
    /// instead of trusting the other reader's stored read. The rest of the
    /// stored analysis (plate, text) is kept either way.
    pub fn from_stored_for_reader(analysis: VehicleAnalysis, number_reader: &str) -> OcrPass {
        let roundel = conrod_core::settings::number_reader_word(number_reader)
            == conrod_core::settings::NUMBER_READER_ROUNDEL;
        Self::from_stored_inner(analysis, &move |source| {
            if roundel {
                source == ROUNDEL_SOURCE
            } else {
                matches!(source, "ocr" | "roundel")
            }
        })
    }

    fn from_stored_inner(analysis: VehicleAnalysis, source_ok: &dyn Fn(&str) -> bool) -> OcrPass {
        let source = analysis.number_source.as_deref();
        let ocr_reading = match source {
            Some(src) if source_ok(src) => OcrReading {
                number: analysis.race_number.clone(),
                confidence: analysis.number_conf,
                source: src.to_string(),
            },
            _ => OcrReading::default(),
        };
        let number_trace = vec![format!(
            "stored ocr pass: number {:?} from {:?} at {:.2} (resumed; not re-read)",
            ocr_reading.number, ocr_reading.source, ocr_reading.confidence
        )];
        OcrPass {
            analysis,
            roundels: Vec::new(),
            tokens: Vec::new(),
            ocr_reading,
            number_trace,
            failures: Vec::new(),
        }
    }
}

/// How the OCR stage folds a fresh pass into what an earlier run stored.
#[derive(Debug, Clone, Copy)]
pub struct OcrMerge {
    /// A full re-read: the photographer asked for the subject to be read again,
    /// so what OCR reads now replaces what OCR read before, including nothing.
    /// An incremental run only fills in, and never drops an earlier read.
    pub full: bool,
    /// The plate reader is on for this run, so this pass is authoritative for
    /// the plate.
    pub reads_plates: bool,
    /// The vision stage runs after this pass in the same run and will read the
    /// number again, so an earlier model-sourced number is stale, not evidence.
    pub vision_follows: bool,
}

/// Fold one OCR pass into the stored analysis of a subject. Pure, so the
/// re-read rules are testable: a full re-read clears a stale plate or number an
/// earlier run left, an incremental one keeps it, and a number the model read
/// stays unless OCR is more sure of its own (or the model is about to read again).
/// The caller never calls this for a hand-edited subject (`reviewed`).
pub fn merge_ocr_pass(
    mut stored: VehicleAnalysis,
    pass: &VehicleAnalysis,
    how: OcrMerge,
) -> VehicleAnalysis {
    stored.kind = pass.kind.clone();
    stored.is_bike = pass.is_bike;
    if pass.plate.is_some() || stored.plate.is_none() || (how.full && how.reads_plates) {
        stored.plate = pass.plate.clone();
        stored.plate_state = pass.plate_state.clone();
        stored.plate_conf = pass.plate_conf;
        stored.plate_bbox = pass.plate_bbox;
    }
    let from_model = stored
        .number_source
        .as_deref()
        .is_some_and(|src| src.contains("vlm"));
    let keep = stored.race_number.is_some()
        && if how.full && (!from_model || how.vision_follows) {
            // OCR owns this number, or the model is about to redo it: it is
            // stale, not evidence.
            false
        } else {
            pass.race_number.is_none() || (from_model && stored.number_conf >= pass.number_conf)
        };
    if !keep {
        stored.race_number = pass.race_number.clone();
        stored.number_source = pass.number_source.clone();
        stored.number_conf = pass.number_conf;
    }
    stored
}

/// The first identify sub-step: read the plate, the number roundels and the
/// whole-crop text. No model is asked here, and nothing is written: the vision
/// stage (or, with vision off, the caller) persists the result.
pub fn read_ocr(
    crop: &Rgb,
    native: Option<&Rgb>,
    kind: &str,
    is_bike: bool,
    ctx: &Context,
    readers: &mut Readers,
) -> Result<OcrPass, String> {
    let s = ctx.settings;
    let mut a = VehicleAnalysis {
        kind: kind.into(),
        is_bike,
        ..VehicleAnalysis::default()
    };
    let mut failures = Vec::new();
    let Readers {
        plates: plate_models,
        ocr: text_engine,
        roundel: roundel_engine,
        ..
    } = readers;
    let use_roundel = s.number_reader() == conrod_core::settings::NUMBER_READER_ROUNDEL;

    // 1. Registration, and any number roundels the same detector picked up.
    let mut roundels: Vec<(String, f64)> = Vec::new();
    if let (true, Some((detector, reader))) = (s.read_plates, plate_models.as_mut()) {
        match plates::scan_regions(
            crop,
            native,
            ctx.plates,
            detector,
            reader,
            text_engine.as_deref(),
        ) {
            Ok((reading, numbers)) => {
                roundels = numbers;
                if reading.text.is_some() {
                    a.plate = reading.text;
                    a.plate_state = reading.state;
                    a.plate_conf = reading.confidence;
                    // ponytail: only the native-crop box translates to full-frame pixels for free
                    // (see operations.rs); a crop-space box would need cut()'s resize undone too.
                    if reading.bbox_native {
                        a.plate_bbox = reading.bbox;
                    }
                }
            }
            Err(e) => failures.push(format!("plate read: {e}")),
        }
    }

    // Whole-crop OCR, once: the visible text reads it, and in legacy mode the
    // number does too. In Roundel mode race numbers never come from these
    // tokens, so they are read only for text.
    let tokens = match text_engine.as_deref() {
        Some(engine) if s.read_text || (s.read_numbers && !use_roundel && roundels.is_empty()) => {
            engine.read(crop).unwrap_or_else(|e| {
                failures.push(format!("text read: {e}"));
                Vec::new()
            })
        }
        _ => Vec::new(),
    };

    // 2. Competition number, as a candidate the vision stage may confirm.
    // Roundel mode: the v5 reader alone (the plate-crop numbers above are
    // PP-OCR reads and stay only as the plate pass's own evidence). Legacy
    // mode: the long-standing plate-roundel, then whole-crop, reads.
    let mut number_trace = Vec::new();
    let ocr_reading = if s.read_numbers {
        if use_roundel {
            roundel_number(
                crop,
                s,
                roundel_engine.as_ref(),
                &mut failures,
                &mut number_trace,
            )
        } else {
            ocr_number(&roundels, &tokens, a.plate.as_deref(), s)
        }
    } else {
        OcrReading::default()
    };
    a.race_number = ocr_reading.number.clone();
    a.number_source = (!ocr_reading.source.is_empty()).then(|| ocr_reading.source.clone());
    a.number_conf = ocr_reading.confidence;

    Ok(OcrPass {
        analysis: a,
        roundels,
        tokens,
        ocr_reading,
        number_trace,
        failures,
    })
}

/// The Roundel race-number read for one crop, behind the same `OcrReading`
/// the legacy reads produce. The selector scores every candidate first; only
/// then is the choice restricted to the entry list (when one is loaded and
/// non-empty), so class letters and leading zeros match exactly as
/// [`EntryList::get`] matches them, and a probability is never recomputed.
/// Above `roundel_threshold` the winner is the number at its selector
/// probability; below it (or with no candidate) the reader abstains. None of
/// the legacy post-rules (length, years, leading zeros) is applied. A missing
/// or failed reader is a reported failure and an abstention -- PP-OCR is not
/// fallen back to, so no wrong-mode read can be stored as a Roundel one.
fn roundel_number(
    crop: &Rgb,
    s: &Settings,
    reader: Option<&Arc<Mutex<conrod_vision::roundel::RoundelReader>>>,
    failures: &mut Vec<String>,
    trace: &mut Vec<String>,
) -> OcrReading {
    let Some(reader) = reader else {
        failures.push(
            "race-number reader 'roundel' is not loaded; no race number was read \
             (not falling back to PP-OCR)"
                .into(),
        );
        trace.push("roundel: reader not loaded, race number abstained".into());
        return OcrReading {
            source: ROUNDEL_SOURCE.into(),
            ..OcrReading::default()
        };
    };
    let (entries, warning) = entry_list(&s.entry_list);
    if let Some(warning) = warning {
        failures.push(warning);
    }
    let list = entries.as_deref().filter(|l| !l.is_empty());
    let threshold = s.effective_roundel_threshold();
    let mut guard = reader.lock().unwrap_or_else(|e| e.into_inner());
    match guard.read(crop) {
        Ok(reading) => {
            let choice = roundel_choice(&reading, list, threshold);
            trace.push(roundel_trace(&reading, list, threshold, &choice));
            choice
        }
        Err(e) => {
            failures.push(format!("roundel read: {e}"));
            trace.push(format!("roundel: read failed ({e}), race number abstained"));
            OcrReading {
                source: ROUNDEL_SOURCE.into(),
                ..OcrReading::default()
            }
        }
    }
}

/// The `OcrReading` a scored Roundel `Reading` settles on: the winning
/// candidate at its selector probability, or an abstention. Pure, so the
/// entry-list restriction, threshold and abstain rules are testable without
/// model files.
fn roundel_choice(
    reading: &conrod_vision::roundel::Reading,
    list: Option<&EntryList>,
    threshold: f64,
) -> OcrReading {
    let choice = match list {
        Some(list) => reading.choose(Some(&|n: &str| list.get(n).is_some()), threshold),
        None => reading.choose(None, threshold),
    };
    match choice {
        Some(choice) => OcrReading {
            number: Some(choice.number),
            confidence: choice.p,
            source: ROUNDEL_SOURCE.into(),
        },
        None => OcrReading {
            source: ROUNDEL_SOURCE.into(),
            ..OcrReading::default()
        },
    }
}

/// One trace line saying what Roundel did and why it abstained, when it did.
fn roundel_trace(
    reading: &conrod_vision::roundel::Reading,
    list: Option<&EntryList>,
    threshold: f64,
    choice: &OcrReading,
) -> String {
    if let Some(number) = &choice.number {
        return format!(
            "roundel: number {number:?} at {:.2} (threshold {threshold:.2}), \
             {} boxes, {} candidates scored",
            choice.confidence,
            reading.det_n_after_nms,
            reading.candidates.len()
        );
    }
    let best = |listed_only: bool| {
        reading
            .candidates
            .iter()
            .filter(|c| !c.norm.is_empty())
            .filter(|c| !listed_only || list.is_none_or(|l| l.get(&c.norm).is_some()))
            .max_by(|a, b| a.p.total_cmp(&b.p))
    };
    if reading.candidates.is_empty() {
        format!(
            "roundel: no candidates on {} boxes, abstained below {threshold:.2}",
            reading.det_n_after_nms
        )
    } else if list.is_some() && best(true).is_none() {
        match best(false) {
            Some(c) => format!(
                "roundel: no candidate in the entry list (best overall {:?} at {:.2}), abstained",
                c.norm, c.p
            ),
            None => format!("roundel: no readable candidate, abstained below {threshold:.2}"),
        }
    } else if let (Some(listed_best), Some(overall)) = (best(true), best(false)) {
        if overall.p > listed_best.p + conrod_vision::roundel::UNLISTED_MARGIN {
            format!(
                "roundel: stronger unlisted {:?} at {:.2} beats listed {:?} at {:.2}, abstained",
                overall.norm, overall.p, listed_best.norm, listed_best.p
            )
        } else {
            format!(
                "roundel: best {:?} at {:.2} below threshold {threshold:.2}, abstained",
                listed_best.norm, listed_best.p
            )
        }
    } else {
        match best(true) {
            Some(c) => format!(
                "roundel: best {:?} at {:.2} below threshold {threshold:.2}, abstained",
                c.norm, c.p
            ),
            None => format!("roundel: abstained below {threshold:.2}"),
        }
    }
}

/// The vision sub-step: ask the resolved type's question about the subject,
/// then merge its answer with the OCR candidate and the entry list. The number
/// tie-break runs here, at the end of the stage, and only when OCR and the
/// model actually disagree.
pub fn read_vision(
    crop: &Rgb,
    kind: &str,
    is_bike: bool,
    ctx: &Context,
    readers: &mut Readers,
    pass: OcrPass,
    on_prompt: Option<&dyn Fn(&str)>,
) -> Result<Analysed, String> {
    let s = ctx.settings;
    let OcrPass {
        analysis: mut a,
        roundels,
        tokens,
        mut ocr_reading,
        number_trace,
        mut failures,
    } = pass;
    a.kind = kind.into();
    a.is_bike = is_bike;
    let Readers { vlm: describer, .. } = readers;

    let (entries, entry_warning) = entry_list(&s.entry_list);
    // What this album reads: the preset's policy with its overrides. A
    // competition shoot reads numbers and does not ask the model for plates.
    let lanes = s.lanes();
    let racing = lanes.numbers && !lanes.plates;
    // The resolved preset decides whether a detector truck or bus is read with
    // the heavy-vehicle prompt; a truck in any other album stays a road vehicle.
    let preset = ShootPreset::parse(&s.scan_profile);
    let subject = vlm::SubjectKind::for_class(kind, preset);
    // The entry-list fast path settles before the model is asked: a number
    // read strongly enough that names exactly one entry (in the album's
    // group, when set) and contradicts no earlier make/model fills the car
    // from the list instead. Anything else takes the full flow below.
    let model_runs = s.use_vlm && lanes.asks_model();
    let group = Some(s.entry_group.trim()).filter(|g| !g.is_empty());
    let (fast_entry, fast_path) = if model_runs && kind != "person" && lanes.identifies_vehicles() {
        entries
            .as_deref()
            .filter(|list| !list.is_empty())
            .map_or((None, None), |list| {
                fast_path_for(s, list, &ocr_reading, &a, group, racing)
            })
    } else {
        (None, None)
    };
    let mut vlm_prompt = None;
    if model_runs && fast_entry.is_none() {
        if let Some((_, io)) = describer.as_ref() {
            let hints = vlm::VlmHints {
                subject,
                racing,
                candidates: entries
                    .as_deref()
                    .map(EntryList::candidates)
                    .unwrap_or_default(),
                context: ctx.prompt_context.map(str::to_owned),
            };
            let fit = vlm::vehicle_prompt_fit(io, is_bike, &hints);
            // A cut entry list or guidance is said, never silent.
            failures.extend(fit.trimmed);
            let prompt = fit.prompt;
            if let Some(on_prompt) = on_prompt {
                on_prompt(&prompt);
            }
            vlm_prompt = Some(prompt);
        }
    }

    failures.extend(entry_warning);

    // 3. The semantic pass.
    let mut described = VehicleDescription::default();
    let mut vlm_reply = serde_json::Value::Null;
    let mut vlm_attempts = 0;
    let mut vlm_ran = false;
    if let (true, Some((client, io))) = (model_runs && fast_entry.is_none(), describer.as_ref()) {
        let hints = vlm::VlmHints {
            subject,
            racing,
            candidates: entries
                .as_deref()
                .map(EntryList::candidates)
                .unwrap_or_default(),
            context: ctx.prompt_context.map(str::to_owned),
        };
        match vlm::describe_with_reply(client, crop, io, is_bike, &hints) {
            Ok((d, reply, attempts)) => {
                vlm_ran = true;
                vlm_reply = reply;
                vlm_attempts = attempts;
                a.vlm_conf = d.confidence;
                a.model_evidence = d.model_evidence.clone();
                a.model_suggested = d.model_suggested;
                if s.identify_make_model {
                    a.make = d.make.clone();
                    a.model = d.model.clone();
                    a.body_type = d.body_type.clone();
                }
                if s.identify_colour {
                    a.colour = d.colour.clone();
                }
                if s.identify_team {
                    a.team = d.team.clone();
                    a.sponsors = d.sponsors.clone();
                }
                a.driver = d.driver.clone();
                a.country = d.country.clone();
                a.action = d.action.clone();
                a.is_competition = d.is_competition;
                a.description = d.description.clone();
                described = d;
            }
            Err(e @ (VlmError::Stopped | VlmError::Misconfigured(_))) => return Err(e.to_string()),
            Err(e) => failures.push(format!("vehicle description: {e}")),
        }
    }

    // A plate read by the model sees the whole vehicle, so it is kept over the
    // plate reader's crop-level pass, which occasionally clips a character
    // ("78S" for "78SQ"). The reader still fills the field when the model gave
    // none.
    let reader_plate = a.plate.clone();
    if let Some(plate) = described.plate.clone() {
        if reader_plate.as_deref() != Some(plate.as_str()) {
            a.plate = Some(plate);
            a.plate_state = None;
            a.plate_conf = described.confidence.max(0.5);
        }
    }

    // Whole-crop OCR is the weakest number read: off a race car it takes digits
    // out of a sponsor's livery ("253" off a road-going GT-R). Where the model
    // neither claims a number nor this is a race shoot, it is not a number.
    if vlm_ran
        && !racing
        && ocr_reading.source == "ocr"
        && described.race_number.as_deref() != ocr_reading.number.as_deref()
    {
        ocr_reading = OcrReading::default();
    }

    // 4. The number tie-break: OCR, the model and the entry list, resolved
    // once at the end of the vision stage. Only a real disagreement is a
    // tie-break; a subject the model did not number simply keeps OCR's read.
    let listed = |n: &str| entries.as_deref().is_some_and(|list| list.get(n).is_some());
    // With a race list, a whole-crop OCR digit run the list does not have is a
    // livery or sponsor read ("220" off a GR Supra), not a number.
    if ocr_reading.source == "ocr"
        && entries.as_deref().is_some_and(|list| !list.is_empty())
        && ocr_reading.number.as_deref().is_some_and(|n| !listed(n))
    {
        ocr_reading = OcrReading::default();
    }
    let vlm_number = s
        .read_numbers
        .then(|| {
            trusted_vlm_number(
                &described,
                &roundels,
                &ocr_reading,
                a.plate.as_deref(),
                &tokens,
                entries.as_deref(),
                ctx.seen_numbers,
            )
        })
        .flatten();
    let decision = decide_number(
        &ocr_reading,
        vlm_number.as_deref(),
        described.number_confidence,
        s.ocr_accept_confidence,
        listed,
    );
    let (number, source, mut confidence) = (decision.number, decision.source, decision.confidence);
    let ocr_listed = ocr_reading.number.as_deref().is_some_and(listed);
    let mut trace = vec![
        format!(
            "vlm {vlm_attempts} ask(s): number {:?} ({:?}), make {:?}, model {:?}, evidence {:?}, competition {}",
            described.race_number,
            described.number_confidence,
            described.make,
            described.model,
            described.model_evidence,
            described.is_competition
        ),
        format!(
            "ocr number {:?} from {} (listed={ocr_listed}), roundels {roundels:?}",
            ocr_reading.number, ocr_reading.source
        ),
        format!("trusted vlm number {vlm_number:?}"),
        format!("merged {number:?} from {source:?} at {confidence:.2}"),
        format!(
            "plate model {:?} / reader {reader_plate:?} -> {:?}",
            described.plate, a.plate
        ),
    ];
    if decision.tie_break {
        trace.push(format!(
            "tie-break: ocr {:?} vs vlm {:?} -> {number:?} from {source:?}",
            ocr_reading.number, vlm_number
        ));
    }
    trace.extend(number_trace);
    // Agreement can score above the model's own confidence; keep that ceiling,
    // so a nose-board read keeps its penalty even when OCR agrees.
    let from_vlm = vlm_number.is_some() && number == vlm_number;
    if from_vlm {
        confidence = confidence.min(described.number_confidence);
    }
    a.race_number = number;
    a.number_source = source;
    a.number_conf = confidence;

    // 4b. A driver name on the car identifies the entry more reliably than a
    // single number read: car 2's nose board says 1, but "Wood" and "Evans" on
    // the windscreen are entry 2. Only a unique, strong driver match corrects
    // a conflicting number (see `evidence_entry`); a team alone runs two cars
    // and proves nothing.
    let mut evidence_group = None;
    if let Some(list) = entries.as_deref() {
        if !list.is_empty() {
            if let Some(entry) = evidence_entry(&a, &described, list) {
                let agrees = a
                    .race_number
                    .as_deref()
                    .is_some_and(|number| list.names(number, entry));
                // The name also says which car it is where the number is listed
                // for several and the album has no group.
                evidence_group = [&entry.group, &entry.class]
                    .into_iter()
                    .flatten()
                    .find(|g| {
                        matches!(list.lookup(&entry.number, Some(g)), Lookup::Unique(e) if e == entry)
                    })
                    .cloned();
                if !agrees {
                    trace.push(format!(
                        "entry evidence: car {} from a driver name replaces number {:?} at {:.2}",
                        entry.number, a.race_number, a.number_conf
                    ));
                    a.race_number = Some(entry.number.clone());
                    a.number_source = Some("entry".into());
                    a.number_conf = 0.9;
                }
            }
        }
    }

    let group = group.or(evidence_group.as_deref());

    // 4c. The fast path: the number named one entry, so the entry is the car and
    // the model was not asked. The read confidence stays the number reader's own.
    if let Some(entry) = &fast_entry {
        let confidence = ocr_reading.confidence.min(1.0);
        a.race_number = Some(entry.number.clone());
        a.number_source = Some("entry".into());
        a.number_conf = confidence;
        a.is_competition = true;
        if a.sponsors.is_empty() {
            a.sponsors = entry.sponsors.clone();
        }
    }

    let read = [
        "make",
        "model",
        "team",
        "driver",
        "model_evidence",
        "model_suggested",
    ]
    .into_iter()
    .map(|key| {
        let value = match key {
            "make" => serde_json::json!(a.make),
            "model" => serde_json::json!(a.model),
            "team" => serde_json::json!(a.team),
            "driver" => serde_json::json!(a.driver),
            "model_evidence" => serde_json::json!(a.model_evidence),
            _ => serde_json::json!(a.model_suggested),
        };
        (key.to_string(), value)
    })
    .collect();
    let entry_team = entries
        .as_deref()
        .is_some_and(|list| apply_entry(&mut a, list, group));
    trace.push(format!(
        "entry list: team {:?} (from list={entry_team}), make {:?}, model {:?}",
        a.team, a.make, a.model
    ));

    // 5. Free text, minus anything already captured as a field.
    a.team_corroborated = entry_team;
    if s.read_text {
        let key = |t: &str| -> String {
            t.to_uppercase()
                .chars()
                .filter(|c| c.is_alphanumeric())
                .collect()
        };
        let mut seen: HashSet<String> = a
            .sponsors
            .iter()
            .chain(&a.team)
            .chain(&a.driver)
            .chain(&a.country)
            .chain(&a.plate)
            .chain(&a.plate_state)
            .chain(&a.race_number)
            .map(|t| key(t))
            .collect();
        let exclude: Vec<String> = seen.iter().cloned().collect();
        let found = ocr::visible_text(&tokens, s, &exclude);
        // The model's livery reading and OCR's often overlap; keep the union.
        a.text = described
            .livery_text
            .iter()
            .chain(&found)
            .filter(|t| {
                let k = key(t);
                !k.is_empty() && seen.insert(k)
            })
            .take(s.max_text_items.max(0) as usize)
            .cloned()
            .collect();
        // Only OCR counts as evidence for a team name the model reported:
        // its own livery text would "confirm" its own invention.
        a.team_corroborated = entry_team || corroborated(a.team.as_deref(), &found);
    }

    // Last, and only into the gaps: what was read on the day always wins.
    registry::fill(&mut a, ctx.known);

    let mut extra = serde_json::Map::new();
    extra.insert("number_reader".into(), serde_json::json!(s.number_reader()));
    if let Some(group) = group.filter(|_| entries.is_some()) {
        extra.insert("entry_group".into(), serde_json::json!(group));
    }
    if let Some(report) = &fast_path {
        extra.insert("fast_path".into(), serde_json::json!(report.taken));
        extra.insert("fast_path_why".into(), serde_json::json!(report.code));
        trace.push(format!("fast path {}: {}", report.code, report.detail));
    }

    Ok(Analysed {
        analysis: a,
        failures,
        trace,
        vlm_reply,
        vlm_attempts,
        vlm_prompt,
        read,
        entries,
        fast_path,
        extra,
    })
}

/// Settles the entry-list fast path for one crop: the entry to fill the car
/// from (when the model need not be asked) and the report to store either way.
/// An earlier make or model on the analysis (a stored run, or a classifier
/// that ran before this stage) must not contradict the entry, and a subject
/// edited by hand (a typed number, or a make/model marked manual) is never
/// taken. The confidence floor is `entry_fast_path_confidence` -- for a
/// Roundel read, the selector probability against its conservative threshold.
fn fast_path_for(
    s: &Settings,
    list: &EntryList,
    reading: &OcrReading,
    a: &VehicleAnalysis,
    group: Option<&str>,
    racing: bool,
) -> (Option<Entry>, Option<FastPathReport>) {
    let skipped = |skip: fastpath::Skip| {
        (
            None,
            Some(FastPathReport {
                taken: false,
                code: skip.code(),
                detail: skip.detail(),
            }),
        )
    };
    if !s.entry_fast_path {
        return skipped(fastpath::Skip::Off);
    }
    let hand_edited = a.number_source.as_deref() == Some("manual")
        || a.model_evidence.as_deref() == Some("manual");
    let request = fastpath::Request {
        list,
        number: reading.number.as_deref(),
        source: &reading.source,
        confidence: reading.confidence,
        min_confidence: s.effective_entry_fast_path_confidence(),
        hand_edited,
        group,
        racing,
        prior_make: a.make.as_deref(),
        prior_model: a.model.as_deref(),
    };
    match fastpath::decide(&request) {
        Ok(entry) => {
            let detail = fastpath::taken_detail(entry, &reading.source, reading.confidence);
            (
                Some(entry.clone()),
                Some(FastPathReport {
                    taken: true,
                    code: "taken",
                    detail,
                }),
            )
        }
        Err(skip) => skipped(skip),
    }
}

/// The number one subject's candidates settle on, with whether this was a real
/// tie-break (OCR and the model both spoke and disagreed).
#[derive(Debug, Clone, PartialEq)]
pub struct NumberDecision {
    pub number: Option<String>,
    pub source: Option<String>,
    pub confidence: f64,
    pub tie_break: bool,
}

/// The OCR/VLM/entry-list candidate choice, run once per subject at the end of
/// the vision stage. Kept deterministic and identical to the long-standing
/// merge gates, so number accuracy does not move.
pub fn decide_number(
    ocr: &OcrReading,
    vlm_number: Option<&str>,
    vlm_confidence: f64,
    accept_confidence: f64,
    listed: impl Fn(&str) -> bool,
) -> NumberDecision {
    let ocr_listed = ocr.number.as_deref().is_some_and(&listed);
    let tie_break = match (ocr.number.as_deref(), vlm_number) {
        (Some(ocr), Some(vlm)) => ocr != vlm,
        _ => false,
    };
    // A Roundel read carries its own gate: `roundel_threshold` was applied
    // when it was read (or when it was stored), so the legacy PP-OCR accept
    // floor and its lone-read markdown do not apply to it. With a model
    // number the reconciliation below is unchanged -- the model still wins,
    // and agreement still boosts.
    let roundel = ocr.source == ROUNDEL_SOURCE;
    let accept = if roundel { 0.0 } else { accept_confidence };
    let (number, source, confidence) = match vlm_number {
        Some(v) if listed(v) && !ocr_listed => merge_number(
            &OcrReading::default(),
            Some(v),
            vlm_confidence,
            accept_confidence,
        ),
        _ => merge_number(ocr, vlm_number, vlm_confidence, accept),
    };
    let confidence = if roundel
        && vlm_number.is_none()
        && number.as_deref() == ocr.number.as_deref()
        && ocr.number.is_some()
    {
        ocr.confidence.clamp(0.0, 1.0)
    } else {
        confidence
    };
    NumberDecision {
        number,
        source,
        confidence,
        tie_break,
    }
}

/// The number the crop itself gives: a roundel read (a localised, upscaled
/// region) beats whole-crop OCR, and anything plate-shaped is thrown away, since
/// a registration taken for a number would be wrong in a way that is hard to see.
fn ocr_number(
    roundels: &[(String, f64)],
    tokens: &[ocr::Token],
    plate: Option<&str>,
    s: &Settings,
) -> OcrReading {
    let reading = match roundels.first() {
        Some((token, score)) => OcrReading {
            number: Some(token.clone()),
            confidence: (score + 0.15).min(1.0),
            source: "roundel".into(),
        },
        None => match ocr::read_number(tokens, s) {
            Some((number, confidence)) => OcrReading {
                number: Some(number),
                confidence,
                source: "ocr".into(),
            },
            None => OcrReading::default(),
        },
    };
    match reading.number.as_deref() {
        Some(n) => {
            if Some(n) == plate || plates::looks_like_plate(n) {
                return OcrReading::default();
            }
            if let Some(p) = plate {
                let p_digits: String = p.chars().filter(|c| c.is_ascii_digit()).collect();
                if !p_digits.is_empty()
                    && (p_digits == n
                        || p_digits.trim_start_matches('0') == n.trim_start_matches('0'))
                {
                    return OcrReading::default();
                }
            }
            reading
        }
        _ => reading,
    }
}

/// The model will put a competition number on a road car if asked hard enough
/// (a highway-patrol wagon came back as #220). When it has itself said this is
/// not a competition vehicle its number is no evidence, unless a roundel
/// detection or the OCR read agrees.
///
/// The number is chosen from every candidate the model reported (see
/// [`choose_race_number`]): the entry list first, then the most prominent
/// panel, then what the burst has already shown. OCR is only a veto here, never
/// a vote.
#[allow(clippy::too_many_arguments)]
fn trusted_vlm_number(
    described: &VehicleDescription,
    roundels: &[(String, f64)],
    ocr_number: &OcrReading,
    plate: Option<&str>,
    tokens: &[ocr::Token],
    list: Option<&EntryList>,
    seen: &HashMap<String, u32>,
) -> Option<String> {
    let candidates = vlm_candidates(described, plate);
    if candidates.is_empty() {
        return None;
    }
    let listed = |n: &str| list.is_some_and(|l| l.get(n).is_some());
    let claim = choose_race_number(&candidates, listed, seen)?;
    let claim_digits = conrod_core::race_number::digits(&claim);
    if let Some(p) = plate {
        let p_digits: String = p.chars().filter(|c| c.is_ascii_digit()).collect();
        if !p_digits.is_empty()
            && (p_digits == claim_digits
                || p_digits.trim_start_matches('0') == claim_digits.trim_start_matches('0'))
        {
            return None;
        }
    }
    if list.is_some_and(|l| l.get(&claim).is_some()) {
        return Some(claim);
    }
    // A class letter is not a digit: `C47` is a two-digit number, and OCR
    // disagreement should not veto it as if it were three digits long.
    if !tokens.is_empty()
        && claim_digits.len() >= 3
        && roundels.is_empty()
        && ocr_number.number.as_deref() != Some(&claim)
    {
        return None;
    }
    let disowned = !described.is_competition
        && roundels.is_empty()
        && ocr_number.number.as_deref() != Some(&claim);
    (!disowned).then_some(claim)
}

/// Every number the model reported, filtered to what can be a race number: a
/// digit run of at most three, not a year and not a slice of the plate. Older
/// replies have only `race_number`, so it is always included.
fn vlm_candidates(described: &VehicleDescription, plate: Option<&str>) -> Vec<NumberCandidate> {
    let plate_digits: String = plate
        .unwrap_or_default()
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    let mut out: Vec<NumberCandidate> = Vec::new();
    let fallback = described
        .race_number
        .as_ref()
        .map(|number| NumberCandidate {
            number: number.clone(),
            location: String::new(),
        });
    for candidate in described.numbers.iter().chain(fallback.iter()) {
        // The class letter painted with the number belongs to it (`C151`), so it
        // is kept; the year and length rules live in `race_number::normalise`.
        let Some(number) = conrod_core::race_number::normalise(&candidate.number, 1, 4) else {
            continue;
        };
        let digits = conrod_core::race_number::digits(&number);
        if digits.is_empty() || digits.len() > 3 {
            continue;
        }
        if !plate_digits.is_empty()
            && (plate_digits == digits
                || plate_digits.trim_start_matches('0') == digits.trim_start_matches('0'))
        {
            continue;
        }
        if out
            .iter()
            .any(|c| conrod_core::race_number::same(&c.number, &number))
        {
            continue;
        }
        out.push(NumberCandidate {
            number,
            location: candidate.location.clone(),
        });
    }
    out
}

type EntryCache = Option<(String, Option<SystemTime>, Option<Arc<EntryList>>)>;
static ENTRY_LIST: Mutex<EntryCache> = Mutex::new(None);

/// The race entry list at `path`, loaded once and reloaded when the file's
/// modified time changes. The warning is only returned by the load that failed,
/// so a bad file is reported once rather than per crop.
fn entry_list(path: &str) -> (Option<Arc<EntryList>>, Option<String>) {
    let path = path.trim();
    if path.is_empty() {
        return (None, None);
    }
    let stamp = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    {
        let cache = ENTRY_LIST.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((p, t, list)) = cache.as_ref() {
            if p == path && *t == stamp {
                return (list.clone(), None);
            }
        }
    }
    // Read and parse outside the lock: a second crop racing here may load the
    // same file too, and the last one stored wins.
    let (list, warning) = match entrylist::load(Path::new(path)) {
        Ok(list) => (Some(Arc::new(list)), None),
        Err(e) => (None, Some(format!("entry list ignored: {e}"))),
    };
    let mut cache = ENTRY_LIST.lock().unwrap_or_else(|e| e.into_inner());
    *cache = Some((path.to_string(), stamp, list.clone()));
    (list, warning)
}

/// The one entry a driver name on the car points at. The model's visible text
/// is the strongest source; its own driver/team fields are the fallback. Team
/// names alone never decide because one team runs two cars. A surname alone
/// (score 2) may fill a missing number but never replace a conflicting one:
/// sponsor words (Best, Wood, King) are surnames too (#47). Only a full name
/// or two surnames naming one entry (score 3+) may correct a number.
fn evidence_entry<'a>(
    a: &VehicleAnalysis,
    described: &VehicleDescription,
    list: &'a EntryList,
) -> Option<&'a conrod_core::entrylist::Entry> {
    let mut evidence = described.livery_text.clone();
    evidence.extend(a.driver.iter().cloned());
    evidence.extend(a.team.iter().cloned());
    let matched = list.evidence_match(&evidence)?;
    let conflicts = a
        .race_number
        .as_deref()
        .is_some_and(|number| !list.names(number, matched.entry));
    if conflicts && matched.score < 3 {
        return None;
    }
    Some(matched.entry)
}

/// Fills the car from the entry list, where the final number is in it: team,
/// drivers, make/model (the list wins over a missing, suggested or differing
/// model read) and sponsors spelled as the list has them. A number missing
/// from a non-empty list is kept but trusted half as much, and fills nothing.
/// A number listed for several cars fills only what those share.
/// Returns whether the team came from the list.
fn apply_entry(a: &mut VehicleAnalysis, list: &EntryList, group: Option<&str>) -> bool {
    if list.is_empty() {
        return false;
    }
    let resolved = a
        .race_number
        .as_deref()
        .and_then(|n| list.resolve(n, group));
    let Some(entry) = resolved.map(|r| r.entry) else {
        if a.race_number.is_some() {
            a.number_conf *= 0.5;
        }
        canonical_sponsors(a, &list.sponsors());
        return false;
    };
    if let Some(team) = &entry.team {
        a.team = Some(team.clone());
    }
    if !entry.drivers.is_empty() {
        a.driver = Some(entry.drivers.join(", "));
    }
    let differs = |have: &Option<String>, want: &Option<String>| {
        want.as_deref()
            .is_some_and(|w| !have.as_deref().is_some_and(|h| h.eq_ignore_ascii_case(w)))
    };
    let disputed = a.make.is_none()
        || a.model.is_none()
        || a.model_suggested
        || differs(&a.make, &entry.make)
        || differs(&a.model, &entry.model);
    if disputed && (entry.make.is_some() || entry.model.is_some()) {
        if let Some(make) = &entry.make {
            a.make = Some(make.clone());
        }
        if let Some(model) = &entry.model {
            a.model = Some(model.clone());
            a.model_suggested = false;
            a.model_evidence = Some("entry_list".into());
        }
    }
    if entry.sponsors.is_empty() {
        canonical_sponsors(a, &list.sponsors());
    } else {
        canonical_sponsors(a, &entry.sponsors);
    }
    entry.team.is_some()
}

/// Spells each read sponsor as the list does where they match; unmatched reads
/// are kept as read, and nothing is added from the list.
fn canonical_sponsors(a: &mut VehicleAnalysis, known: &[String]) {
    let mut out: Vec<String> = Vec::new();
    for read in &a.sponsors {
        let name = known.iter().find(|k| same_sponsor(read, k)).unwrap_or(read);
        if !out.contains(name) {
            out.push(name.clone());
        }
    }
    a.sponsors = out;
}

fn same_sponsor(read: &str, known: &str) -> bool {
    let (r, k) = (sponsor_key(read), sponsor_key(known));
    if r.is_empty() || k.is_empty() {
        return false;
    }
    let (short, long) = if r.len() <= k.len() {
        (&r, &k)
    } else {
        (&k, &r)
    };
    (short.len() >= 4 && long.contains(short.as_str())) || similar(&r, &k)
}

fn sponsor_key(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Edit distance ratio of at least 0.85 between the longer string's length.
fn similar(a: &str, b: &str) -> bool {
    let longest = a.chars().count().max(b.chars().count());
    longest > 0 && 1.0 - edit_distance(a, b) as f64 / longest as f64 >= 0.85
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cur = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != *cb)).min(row[j] + 1).min(cur + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(text: &str, confidence: f64) -> ocr::Token {
        ocr::Token {
            text: text.into(),
            confidence,
            area: 0.05,
        }
    }

    /// The tiebreak with no burst history, which is what a first frame sees.
    fn trusted(
        described: &VehicleDescription,
        roundels: &[(String, f64)],
        ocr: &OcrReading,
        plate: Option<&str>,
        tokens: &[ocr::Token],
        list: Option<&EntryList>,
    ) -> Option<String> {
        trusted_vlm_number(
            described,
            roundels,
            ocr,
            plate,
            tokens,
            list,
            &HashMap::new(),
        )
    }

    const TWO_ENTRIES: &str = "number,team,drivers,make,model,sponsors\n\
        7,Team Alpha,Ann Ash; Ben Birch,Ford,Mustang,Mobil 1;Optus\n\
        42,Team Beta,Cal Cole,Toyota,GR Supra,Liqui Moly\n";

    #[test]
    fn a_number_in_the_list_fills_the_car_from_it() {
        let list = entrylist::parse(TWO_ENTRIES).unwrap();
        let mut a = VehicleAnalysis {
            race_number: Some("7".into()),
            number_conf: 0.9,
            make: Some("Ford".into()),
            model: Some("Focus".into()),
            model_suggested: true,
            sponsors: vec!["MOBIL 1".into(), "Random Co".into()],
            ..VehicleAnalysis::default()
        };
        assert!(apply_entry(&mut a, &list, None));
        assert_eq!(a.team.as_deref(), Some("Team Alpha"));
        assert_eq!(a.driver.as_deref(), Some("Ann Ash, Ben Birch"));
        assert_eq!(a.make.as_deref(), Some("Ford"));
        assert_eq!(a.model.as_deref(), Some("Mustang"));
        assert!(!a.model_suggested);
        assert_eq!(a.model_evidence.as_deref(), Some("entry_list"));
        assert_eq!(a.sponsors, ["Mobil 1", "Random Co"]);
        assert_eq!(a.number_conf, 0.9);
    }

    #[test]
    fn a_number_missing_from_the_list_is_kept_but_doubted() {
        let list = entrylist::parse(TWO_ENTRIES).unwrap();
        let mut a = VehicleAnalysis {
            race_number: Some("99".into()),
            number_conf: 0.8,
            ..VehicleAnalysis::default()
        };
        assert!(!apply_entry(&mut a, &list, None));
        assert_eq!(a.race_number.as_deref(), Some("99"));
        assert!((a.number_conf - 0.4).abs() < 1e-9);
        assert_eq!(a.team, None);
        assert_eq!(a.driver, None);
    }

    #[test]
    fn a_driver_name_corrects_a_conflicting_number() {
        let list = entrylist::parse(
            r#"[{"number":"2","drivers":["Ryan Wood","Jaxon Evans"]},
                {"number":"1","drivers":["Chaz Mostert"]}]"#,
        )
        .unwrap();
        // The windscreen names both of car 2's drivers: strong evidence, so
        // it corrects even a confident conflicting number read.
        let a = VehicleAnalysis {
            race_number: Some("1".into()),
            number_conf: 0.95,
            ..VehicleAnalysis::default()
        };
        let described = VehicleDescription {
            livery_text: vec!["Wood".into(), "Evans".into()],
            ..VehicleDescription::default()
        };
        let entry = evidence_entry(&a, &described, &list).unwrap();
        assert_eq!(entry.number, "2");
        assert!(evidence_entry(
            &VehicleAnalysis::default(),
            &VehicleDescription::default(),
            &list
        )
        .is_none());
    }

    #[test]
    fn a_sponsor_surname_alone_never_replaces_a_conflicting_number() {
        // #47: "BEST" is a sponsor word on car 88 and also car 3's driver
        // surname. Alone it must not replace the agreed conflicting number,
        // but it may fill a blank one; a full name may correct.
        let list = entrylist::parse(
            r#"[{"number":"3","drivers":["Zak Best"]},
                {"number":"88","drivers":["Ann Archer"]}]"#,
        )
        .unwrap();
        let described = VehicleDescription {
            livery_text: vec!["BEST".into()],
            ..VehicleDescription::default()
        };
        let car88 = VehicleAnalysis {
            race_number: Some("88".into()),
            number_conf: 0.95,
            ..VehicleAnalysis::default()
        };
        assert!(evidence_entry(&car88, &described, &list).is_none());
        // A shared family name still amounts to just one word on the car.
        let family =
            entrylist::parse(r#"[{"number":"3","drivers":["Zak Best","Ann Best"]}]"#).unwrap();
        assert!(evidence_entry(&car88, &described, &family).is_none());
        let blank = VehicleAnalysis::default();
        assert_eq!(
            evidence_entry(&blank, &described, &list).unwrap().number,
            "3"
        );
        let full = VehicleDescription {
            livery_text: vec!["Zak Best".into()],
            ..VehicleDescription::default()
        };
        assert_eq!(evidence_entry(&car88, &full, &list).unwrap().number, "3");
    }

    #[test]
    fn leading_zeros_find_the_entry() {
        let list = entrylist::parse(TWO_ENTRIES).unwrap();
        let mut a = VehicleAnalysis {
            race_number: Some("0042".into()),
            number_conf: 0.9,
            ..VehicleAnalysis::default()
        };
        assert!(apply_entry(&mut a, &list, None));
        assert_eq!(a.team.as_deref(), Some("Team Beta"));
        assert_eq!(a.model.as_deref(), Some("GR Supra"));
    }

    #[test]
    fn an_empty_list_changes_nothing() {
        let list = entrylist::parse("number,team\n").unwrap();
        let mut a = VehicleAnalysis {
            race_number: Some("7".into()),
            number_conf: 0.9,
            ..VehicleAnalysis::default()
        };
        assert!(!apply_entry(&mut a, &list, None));
        assert_eq!(a.race_number.as_deref(), Some("7"));
        assert_eq!(a.number_conf, 0.9);
        assert_eq!(a.team, None);
    }

    #[test]
    fn an_empty_path_or_a_missing_file_is_no_list() {
        assert!(entry_list("").0.is_none());
        assert!(entry_list("   ").0.is_none());
        let missing = std::env::temp_dir().join("conrod-no-such-entry-list.csv");
        let (list, warning) = entry_list(&missing.to_string_lossy());
        assert!(list.is_none());
        assert!(warning.is_some());
    }

    #[test]
    fn sponsor_spellings_are_matched_loosely() {
        assert!(same_sponsor("Optus Sport", "Optus"));
        assert!(same_sponsor("Liqui-Moly", "Liqui Moly"));
        assert!(!same_sponsor("Castrol", "Mobil 1"));
    }

    #[test]
    fn a_roundel_beats_whole_crop_ocr() {
        let s = Settings::default();
        let r = ocr_number(&[("77".into(), 0.6)], &[token("12", 0.99)], None, &s);
        assert_eq!(
            (r.number.as_deref(), r.source.as_str()),
            (Some("77"), "roundel")
        );
        assert!((r.confidence - 0.75).abs() < 1e-9);
    }

    #[test]
    fn a_plate_shaped_number_is_discarded() {
        let s = Settings::default();
        assert_eq!(
            ocr_number(&[], &[token("12", 0.9)], Some("12"), &s).number,
            None
        );
        assert_eq!(
            ocr_number(&[("12".into(), 0.9)], &[], Some("12"), &s).number,
            None
        );
        assert_eq!(
            ocr_number(&[], &[token("12", 0.9)], Some("ABC123"), &s)
                .number
                .as_deref(),
            Some("12")
        );
    }

    #[test]
    fn the_models_number_on_a_road_car_is_no_evidence() {
        let road_car = VehicleDescription {
            race_number: Some("220".into()),
            is_competition: false,
            ..VehicleDescription::default()
        };
        let none = OcrReading::default();
        assert_eq!(trusted(&road_car, &[], &none, None, &[], None), None);
        // ...unless OCR read the same number, or a roundel was found.
        let same = OcrReading {
            number: Some("220".into()),
            confidence: 0.5,
            source: "ocr".into(),
        };
        assert_eq!(
            trusted(&road_car, &[], &same, None, &[], None).as_deref(),
            Some("220")
        );
        assert_eq!(
            trusted(&road_car, &[("5".into(), 0.5)], &none, None, &[], None).as_deref(),
            Some("220")
        );
        let racer = VehicleDescription {
            is_competition: true,
            ..road_car
        };
        assert_eq!(
            trusted(&racer, &[], &none, None, &[], None).as_deref(),
            Some("220")
        );
    }

    #[test]
    fn a_listed_number_is_trusted_without_ocr_agreement() {
        let list = entrylist::parse("number,team\n142,Team Gamma\n").unwrap();
        let racer = VehicleDescription {
            race_number: Some("142".into()),
            is_competition: true,
            ..VehicleDescription::default()
        };
        let none = OcrReading::default();
        let tok = vec![token("GAMMA", 0.9)];
        assert_eq!(
            trusted(&racer, &[], &none, None, &tok, Some(&list)).as_deref(),
            Some("142")
        );
        assert_eq!(trusted(&racer, &[], &none, None, &tok, None), None);
    }

    #[test]
    fn trusted_vlm_number_rejects_hallucinations_and_plate_substrings() {
        let racer = VehicleDescription {
            race_number: Some("100".into()),
            is_competition: true,
            ..VehicleDescription::default()
        };
        let none = OcrReading::default();
        // Rejected because "100" is part of registration plate "TZ100"
        assert_eq!(trusted(&racer, &[], &none, Some("TZ100"), &[], None), None);

        // Rejected because 4-digit year
        let year_car = VehicleDescription {
            race_number: Some("2023".into()),
            is_competition: true,
            ..VehicleDescription::default()
        };
        assert_eq!(trusted(&year_car, &[], &none, None, &[], None), None);

        // Rejected uncorroborated 3-digit number when OCR tokens are present
        let tok = vec![token("FORD", 0.9)];
        assert_eq!(trusted(&racer, &[], &none, None, &tok, None), None);
    }

    #[test]
    fn a_two_digit_class_number_is_judged_by_its_digits_not_its_characters() {
        // `C47` is two digits behind a class letter, so OCR disagreement does
        // not veto it the way it vetoes an uncorroborated three-digit number.
        let racer = VehicleDescription {
            race_number: Some("C47".into()),
            is_competition: true,
            ..VehicleDescription::default()
        };
        let none = OcrReading::default();
        let tok = vec![token("FORD", 0.9)];
        assert_eq!(
            trusted(&racer, &[], &none, None, &tok, None).as_deref(),
            Some("C47")
        );
        // The plate check compares digit runs: AB47 still vetoes C47.
        assert_eq!(trusted(&racer, &[], &none, Some("AB47"), &[], None), None);
        // A plain three-digit number keeps the veto.
        let plain = VehicleDescription {
            race_number: Some("147".into()),
            is_competition: true,
            ..VehicleDescription::default()
        };
        assert_eq!(trusted(&plain, &[], &none, None, &tok, None), None);
    }

    #[test]
    fn the_number_tie_break_runs_only_when_ocr_and_the_model_disagree() {
        let ocr = OcrReading {
            number: Some("7".into()),
            confidence: 0.9,
            source: "ocr".into(),
        };
        let agreed = decide_number(&ocr, Some("7"), 0.9, 0.8, |_| false);
        assert!(!agreed.tie_break, "agreement is not a tie-break");
        assert_eq!(agreed.number.as_deref(), Some("7"));

        let differed = decide_number(&ocr, Some("9"), 0.9, 0.8, |_| false);
        assert!(differed.tie_break, "two candidates, one choice");
        assert!(differed.number.is_some());

        let ocr_only = decide_number(&ocr, None, 0.0, 0.8, |_| false);
        assert!(!ocr_only.tie_break, "no model answer is not a disagreement");
        assert_eq!(ocr_only.number.as_deref(), Some("7"));

        // An entry-list number the model read beats an OCR read the list lacks.
        let listed = decide_number(&ocr, Some("12"), 0.9, 0.8, |n| n == "12");
        assert!(listed.tie_break);
        assert_eq!(listed.number.as_deref(), Some("12"));
        assert_eq!(listed.source.as_deref(), Some("vlm"));
    }

    #[test]
    fn the_tiebreak_prefers_a_listed_number_then_the_biggest_panel() {
        let racer = VehicleDescription {
            race_number: Some("99".into()),
            numbers: vec![
                NumberCandidate {
                    number: "7".into(),
                    location: "windscreen".into(),
                },
                NumberCandidate {
                    number: "99".into(),
                    location: "door".into(),
                },
            ],
            is_competition: true,
            ..VehicleDescription::default()
        };
        let none = OcrReading::default();
        // No list: the door panel wins over the windscreen.
        assert_eq!(
            trusted(&racer, &[], &none, None, &[], None).as_deref(),
            Some("99")
        );
        // With a list, its number wins even though it is on a smaller panel.
        let list = entrylist::parse("number,team\n7,Team Alpha\n").unwrap();
        assert_eq!(
            trusted(&racer, &[], &none, None, &[], Some(&list)).as_deref(),
            Some("7")
        );
    }

    #[test]
    fn the_burst_history_settles_two_equally_prominent_panels() {
        let racer = VehicleDescription {
            race_number: Some("5".into()),
            numbers: vec![
                NumberCandidate {
                    number: "12".into(),
                    location: "door".into(),
                },
                NumberCandidate {
                    number: "5".into(),
                    location: "door".into(),
                },
            ],
            is_competition: true,
            ..VehicleDescription::default()
        };
        let none = OcrReading::default();
        let mut seen = HashMap::new();
        seen.insert("12".to_string(), 1);
        seen.insert("5".to_string(), 4);
        assert_eq!(
            trusted_vlm_number(&racer, &[], &none, None, &[], None, &seen).as_deref(),
            Some("5")
        );
        // Without burst history, equally prominent panels keep the model's order.
        assert_eq!(
            trusted(&racer, &[], &none, None, &[], None).as_deref(),
            Some("12")
        );
    }

    #[test]
    fn readers_are_optional_and_the_registry_only_fills_blanks() {
        let s = Settings {
            use_vlm: false,
            read_plates: false,
            read_numbers: false,
            read_text: false,
            ..Settings::default()
        };
        let mut known = HashMap::new();
        known.insert(
            "ABC123".to_string(),
            KnownVehicle {
                make: Some("Holden".into()),
                ..KnownVehicle::default()
            },
        );
        let empty = HashMap::new();
        let ctx = Context {
            settings: &s,
            plates: &plates::PlateOptions::default(),
            known: &known,
            seen_numbers: &empty,
            prompt_context: None,
        };
        let out = analyze(
            &Rgb {
                width: 1,
                height: 1,
                data: vec![0; 3],
            },
            None,
            "car",
            false,
            &ctx,
            &mut Readers::default(),
        )
        .unwrap();
        assert!(out.failures.is_empty());
        assert_eq!(out.analysis.race_number, None);
        assert_eq!(
            out.analysis.make, None,
            "no plate was read, so nothing is filled"
        );
    }

    fn stored(
        number: Option<&str>,
        source: &str,
        conf: f64,
        plate: Option<&str>,
    ) -> VehicleAnalysis {
        VehicleAnalysis {
            race_number: number.map(str::to_string),
            number_source: number.map(|_| source.to_string()),
            number_conf: conf,
            plate: plate.map(str::to_string),
            plate_state: plate.map(|_| "NSW".to_string()),
            plate_conf: if plate.is_some() { 0.9 } else { 0.0 },
            ..VehicleAnalysis::default()
        }
    }

    const FULL: OcrMerge = OcrMerge {
        full: true,
        reads_plates: true,
        vision_follows: true,
    };
    const INCREMENTAL: OcrMerge = OcrMerge {
        full: false,
        reads_plates: true,
        vision_follows: true,
    };

    #[test]
    fn a_full_reread_clears_a_stale_number_and_plate_the_new_pass_does_not_read() {
        // An earlier run read "17" off a bad entry list and a wrong plate.
        let old = stored(Some("17"), "ocr", 0.8, Some("WRONG1"));
        let nothing = stored(None, "", 0.0, None);
        let merged = merge_ocr_pass(old, &nothing, FULL);
        assert_eq!(merged.race_number, None, "the stale number is cleared");
        assert_eq!(merged.number_source, None);
        assert_eq!(merged.plate, None, "the stale plate is cleared");
        assert_eq!(merged.plate_state, None);
    }

    #[test]
    fn a_full_reread_replaces_a_number_the_model_read_when_vision_runs_again() {
        let old = stored(Some("17"), "vlm", 0.95, None);
        let new = stored(Some("23"), "ocr", 0.6, None);
        let merged = merge_ocr_pass(old.clone(), &new, FULL);
        assert_eq!(merged.race_number.as_deref(), Some("23"));
        // With no vision stage behind it, the model's surer number stands.
        let ocr_only = OcrMerge {
            vision_follows: false,
            ..FULL
        };
        let merged = merge_ocr_pass(old, &new, ocr_only);
        assert_eq!(merged.race_number.as_deref(), Some("17"));
    }

    #[test]
    fn an_incremental_run_keeps_what_an_earlier_run_read() {
        let old = stored(Some("17"), "ocr", 0.8, Some("ABC123"));
        let nothing = stored(None, "", 0.0, None);
        let merged = merge_ocr_pass(old, &nothing, INCREMENTAL);
        assert_eq!(merged.race_number.as_deref(), Some("17"));
        assert_eq!(merged.plate.as_deref(), Some("ABC123"));
        // New evidence still fills in and wins over an OCR-sourced number.
        let old = stored(Some("17"), "ocr", 0.8, None);
        let new = stored(Some("23"), "roundel", 0.9, Some("XYZ789"));
        let merged = merge_ocr_pass(old, &new, INCREMENTAL);
        assert_eq!(merged.race_number.as_deref(), Some("23"));
        assert_eq!(merged.plate.as_deref(), Some("XYZ789"));
    }

    #[test]
    fn a_full_reread_leaves_the_plate_alone_when_the_plate_reader_is_off() {
        let old = stored(None, "", 0.0, Some("ABC123"));
        let nothing = stored(None, "", 0.0, None);
        let how = OcrMerge {
            reads_plates: false,
            ..FULL
        };
        let merged = merge_ocr_pass(old, &nothing, how);
        assert_eq!(merged.plate.as_deref(), Some("ABC123"));
    }

    mod roundel_reading {
        use super::*;
        use conrod_vision::roundel::{Candidate, DetSrc, ReaderKind, Reading};

        fn cand(norm: &str, p: f64) -> Candidate {
            Candidate {
                bid: 0,
                det_src: DetSrc::Ours,
                det_conf: 0.5,
                det_rank: 0,
                rel_w: 0.1,
                rel_h: 0.1,
                reader: ReaderKind::Ours,
                text: norm.to_string(),
                norm: norm.to_string(),
                conf: 0.0,
                s_agree: 1.0,
                features: [0.0; 20],
                p,
            }
        }

        fn reading(cands: Vec<Candidate>) -> Reading {
            Reading {
                det_n_after_nms: cands.len(),
                candidates: cands,
                ..Reading::default()
            }
        }

        #[test]
        fn the_choice_is_the_best_scored_candidate_at_its_probability() {
            let r = reading(vec![cand("41", 0.9), cand("571", 0.3)]);
            let chosen = super::super::roundel_choice(&r, None, 0.68);
            assert_eq!(chosen.number.as_deref(), Some("41"));
            assert_eq!(chosen.confidence, 0.9);
            assert_eq!(chosen.source, super::super::ROUNDEL_SOURCE);
        }

        #[test]
        fn below_threshold_abstains() {
            let r = reading(vec![cand("41", 0.67)]);
            let chosen = super::super::roundel_choice(&r, None, 0.68);
            assert_eq!(chosen.number, None);
            let trace = super::super::roundel_trace(&r, None, 0.68, &chosen);
            assert!(trace.contains("below threshold"), "{trace}");
            // The setting's threshold is the gate, not a constant.
            let chosen = super::super::roundel_choice(&r, None, 0.5);
            assert_eq!(chosen.number.as_deref(), Some("41"));
        }

        #[test]
        fn the_entry_list_restricts_after_full_scoring() {
            // The unlisted candidate scores a little higher; with a list
            // loaded only the listed one can win, at its own (full-list)
            // probability. A near tie is the list's to decide (#48).
            let list = entrylist::parse("number,team\n571,Team Beta\n41,Team Alpha\n").unwrap();
            let r = reading(vec![cand("99", 0.35), cand("571", 0.3)]);
            let chosen = super::super::roundel_choice(&r, Some(&list), 0.2);
            assert_eq!(chosen.number.as_deref(), Some("571"));
            assert_eq!(chosen.confidence, 0.3);
            // #48: a much stronger unlisted read (71 at 0.97, missing from
            // the list) must not be dropped for the weaker listed 7 (0.85):
            // abstain, so the vision model is asked instead.
            let list = entrylist::parse("number,team\n7,Seven\n").unwrap();
            let r = reading(vec![cand("71", 0.97), cand("7", 0.85)]);
            let chosen = super::super::roundel_choice(&r, Some(&list), 0.68);
            assert_eq!(chosen.number, None);
            let trace = super::super::roundel_trace(&r, Some(&list), 0.68, &chosen);
            assert!(trace.contains("stronger unlisted"), "{trace}");
            // No listed candidate at all: abstain, and say so.
            let r = reading(vec![cand("99", 0.95)]);
            let chosen = super::super::roundel_choice(&r, Some(&list), 0.0);
            assert_eq!(chosen.number, None);
            let trace = super::super::roundel_trace(&r, Some(&list), 0.0, &chosen);
            assert!(trace.contains("no candidate in the entry list"), "{trace}");
            // An empty list restricts nothing (the caller passes None-like).
            let empty = entrylist::parse("number,team\n").unwrap();
            let chosen = super::super::roundel_choice(&r, None, 0.0);
            assert_eq!(chosen.number.as_deref(), Some("99"));
            assert!(empty.is_empty());
        }

        #[test]
        fn no_legacy_postfilters_on_roundel_reads() {
            // Years, four digits and leading zeros are all kept as read: the
            // legacy PP-OCR rules rejected every one of these.
            for norm in ["2024", "1234", "007", "00", "0"] {
                let r = reading(vec![cand(norm, 0.9)]);
                let chosen = super::super::roundel_choice(&r, None, 0.68);
                assert_eq!(chosen.number.as_deref(), Some(norm), "{norm}");
            }
        }

        #[test]
        fn class_letters_and_leading_zeros_match_the_list() {
            let list = entrylist::parse("number,team\n151,Plain\nC47,Class\n7,Seven\n").unwrap();
            // A class letter the list omits, and zeros the list drops, match.
            let r = reading(vec![cand("C151", 0.9)]);
            assert_eq!(
                super::super::roundel_choice(&r, Some(&list), 0.68)
                    .number
                    .as_deref(),
                Some("C151")
            );
            let r = reading(vec![cand("47", 0.9)]);
            assert_eq!(
                super::super::roundel_choice(&r, Some(&list), 0.68)
                    .number
                    .as_deref(),
                Some("47")
            );
            let r = reading(vec![cand("007", 0.9)]);
            assert_eq!(
                super::super::roundel_choice(&r, Some(&list), 0.68)
                    .number
                    .as_deref(),
                Some("007")
            );
            // A different class letter than the list's is a different car:
            // not listed. (Against the plain `151` above, `A151` would match
            // by the long-standing rule that a letterless entry matches
            // either side; against a `C151` entry it does not.)
            let classed = entrylist::parse("number,team\nC151,Class\n").unwrap();
            let r = reading(vec![cand("A151", 0.9)]);
            assert_eq!(
                super::super::roundel_choice(&r, Some(&classed), 0.68).number,
                None
            );
            let r = reading(vec![cand("C151", 0.9)]);
            assert_eq!(
                super::super::roundel_choice(&r, Some(&classed), 0.68)
                    .number
                    .as_deref(),
                Some("C151")
            );
            // #46: a multi-letter class/model label is not the letterless
            // car with the same digits, while one class letter still is.
            let plain = entrylist::parse("number,team\n3,Three\n").unwrap();
            let r = reading(vec![cand("GT3", 0.9)]);
            assert_eq!(
                super::super::roundel_choice(&r, Some(&plain), 0.68).number,
                None
            );
            let r = reading(vec![cand("C3", 0.9)]);
            assert_eq!(
                super::super::roundel_choice(&r, Some(&plain), 0.68)
                    .number
                    .as_deref(),
                Some("C3")
            );
        }

        #[test]
        fn a_lone_roundel_read_is_not_subject_to_the_ppocr_accept_floor() {
            // 0.70 clears Roundel's 0.68 gate but not ocr_accept_confidence
            // (0.80): as a lone read it stands at its own probability, where
            // a legacy OCR read would be floored and marked down.
            let ocr = OcrReading {
                number: Some("41".into()),
                confidence: 0.70,
                source: ROUNDEL_SOURCE.into(),
            };
            let d = super::super::decide_number(&ocr, None, 0.0, 0.80, |_| false);
            assert_eq!(d.number.as_deref(), Some("41"));
            assert_eq!(d.confidence, 0.70);
            // The model still wins a disagreement (no new precedence rule).
            let d = super::super::decide_number(&ocr, Some("9"), 0.9, 0.80, |_| false);
            assert_eq!(d.number.as_deref(), Some("9"));
            assert_eq!(d.source.as_deref(), Some("vlm"));
            // And agreement still boosts, as before.
            let d = super::super::decide_number(&ocr, Some("41"), 0.9, 0.80, |_| false);
            assert_eq!(d.source.as_deref(), Some("roundel-v5+vlm"));
        }

        #[test]
        fn a_stored_pass_counts_only_for_the_reader_that_wrote_it() {
            let stored = |source: &str| VehicleAnalysis {
                race_number: Some("41".into()),
                number_source: Some(source.into()),
                number_conf: 0.9,
                ..VehicleAnalysis::default()
            };
            let pass = OcrPass::from_stored_for_reader(stored("roundel-v5"), "roundel");
            assert_eq!(pass.ocr_reading.number.as_deref(), Some("41"));
            assert_eq!(pass.ocr_reading.source, "roundel-v5");
            // The other reader's stored number does not cross over.
            let pass = OcrPass::from_stored_for_reader(stored("roundel-v5"), "pp-ocr");
            assert_eq!(pass.ocr_reading.number, None);
            let pass = OcrPass::from_stored_for_reader(stored("ocr"), "roundel");
            assert_eq!(pass.ocr_reading.number, None);
            let pass = OcrPass::from_stored_for_reader(stored("ocr"), "pp-ocr");
            assert_eq!(pass.ocr_reading.number.as_deref(), Some("41"));
            // A hand-typed number is never a stored OCR pass for either.
            let pass = OcrPass::from_stored_for_reader(stored("manual"), "roundel");
            assert_eq!(pass.ocr_reading.number, None);
        }

        #[test]
        fn a_missing_roundel_reader_is_reported_not_fallen_back() {
            let s = Settings {
                number_reader: "roundel".into(),
                ..Settings::default()
            };
            let mut failures = Vec::new();
            let mut trace = Vec::new();
            let crop = Rgb {
                width: 8,
                height: 8,
                data: vec![128; 8 * 8 * 3],
            };
            let chosen = super::super::roundel_number(&crop, &s, None, &mut failures, &mut trace);
            assert_eq!(chosen.number, None);
            assert!(
                failures.iter().any(|f| f.contains("not loaded")),
                "{failures:?}"
            );
            assert!(trace.iter().any(|l| l.contains("not loaded")), "{trace:?}");
        }
    }

    mod fast_path {
        use super::*;
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        const LIST: &str = "number,team,drivers,make,model,sponsors,class,group\n\
            7,Team Alpha,Ann Ash; Ben Birch,Ford,Mustang S650,Mobil 1; Optus,FB,Group A\n\
            42,Team Beta,Cal Cole,Toyota,GR Supra,Liqui Moly,FB,Group A\n\
            10,Team Gamma,Dee Dunn,Toyota,86,,IB,Group B\n\
            10,Team Delta,Eli East,Toyota,86,,IB,Group C\n";

        /// A vision model on loopback that counts the questions it is asked
        /// and always answers "a Porsche 911, number 99".
        struct FakeModel {
            host: String,
            asked: Arc<AtomicUsize>,
            stop: Arc<AtomicBool>,
        }

        impl FakeModel {
            fn start() -> FakeModel {
                let listener = TcpListener::bind("127.0.0.1:0").unwrap();
                listener.set_nonblocking(true).unwrap();
                let host = format!("http://{}", listener.local_addr().unwrap());
                let asked = Arc::new(AtomicUsize::new(0));
                let stop = Arc::new(AtomicBool::new(false));
                let (count, done) = (asked.clone(), stop.clone());
                std::thread::spawn(move || {
                    while !done.load(Ordering::Relaxed) {
                        let Ok((mut stream, _)) = listener.accept() else {
                            std::thread::sleep(std::time::Duration::from_millis(5));
                            continue;
                        };
                        stream.set_nonblocking(false).ok();
                        count.fetch_add(1, Ordering::SeqCst);
                        let mut request = Vec::new();
                        let mut buf = [0u8; 8192];
                        loop {
                            let n = stream.read(&mut buf).unwrap_or(0);
                            request.extend_from_slice(&buf[..n]);
                            let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n")
                            else {
                                if n == 0 {
                                    break;
                                }
                                continue;
                            };
                            let head = String::from_utf8_lossy(&request[..end]).to_lowercase();
                            let length = head
                                .lines()
                                .find_map(|l| l.strip_prefix("content-length:"))
                                .and_then(|v| v.trim().parse::<usize>().ok())
                                .unwrap_or(0);
                            if n == 0 || request.len() >= end + 4 + length {
                                break;
                            }
                        }
                        let reply = br#"{"response":"{\"number\":\"99\",\"number_location\":\"door\",\"numbers\":[],\"visible_text\":[],\"action\":[],\"make\":\"Porsche\",\"model\":\"911\",\"evidence\":\"badge\",\"colour\":\"white\",\"is_competition\":true,\"confidence\":0.9}"}"#;
                        let head = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            reply.len()
                        );
                        let _ = stream.write_all(head.as_bytes());
                        let _ = stream.write_all(reply);
                    }
                });
                FakeModel { host, asked, stop }
            }

            fn asked(&self) -> usize {
                self.asked.load(Ordering::SeqCst)
            }
        }

        impl Drop for FakeModel {
            fn drop(&mut self) {
                self.stop.store(true, Ordering::Relaxed);
            }
        }

        fn list_file(name: &str) -> String {
            let path = std::env::temp_dir()
                .join(format!("conrod-fastpath-{}-{name}.csv", std::process::id()));
            std::fs::write(&path, LIST).unwrap();
            path.to_string_lossy().into_owned()
        }

        fn settings(model: &FakeModel, name: &str) -> Settings {
            Settings {
                use_vlm: true,
                read_numbers: true,
                read_plates: false,
                entry_list: list_file(name),
                vlm_provider: "ollama".into(),
                vlm_host: model.host.clone(),
                vlm_model: "test".into(),
                vlm_max_retries: 1,
                ..Settings::default()
            }
        }

        fn readers(model: &FakeModel, s: &Settings) -> Readers {
            let _ = model;
            Readers {
                vlm: Some((
                    Arc::new(VlmClient::new(Arc::new(vlm::RealClock::default()))),
                    IoSettings::from_core(s),
                )),
                ..Readers::default()
            }
        }

        /// The OCR stage's pass for a roundel read of `number`.
        fn pass(number: &str, confidence: f64, source: &str) -> OcrPass {
            let reading = OcrReading {
                number: Some(number.into()),
                confidence,
                source: source.into(),
            };
            OcrPass {
                analysis: VehicleAnalysis {
                    race_number: reading.number.clone(),
                    number_source: Some(source.into()),
                    number_conf: confidence,
                    ..VehicleAnalysis::default()
                },
                ocr_reading: reading,
                ..OcrPass::default()
            }
        }

        fn run(s: &Settings, model: &FakeModel, pass: OcrPass) -> Analysed {
            let known = HashMap::new();
            let seen = HashMap::new();
            let plate_options = plates::PlateOptions::default();
            let ctx = Context {
                settings: s,
                plates: &plate_options,
                known: &known,
                seen_numbers: &seen,
                prompt_context: None,
            };
            let crop = Rgb {
                width: 8,
                height: 8,
                data: vec![128; 8 * 8 * 3],
            };
            let mut readers = readers(model, s);
            read_vision(&crop, "car", false, &ctx, &mut readers, pass, None).unwrap()
        }

        #[test]
        fn a_confident_listed_number_fills_the_car_and_never_asks_the_model() {
            let model = FakeModel::start();
            let s = settings(&model, "taken");
            let out = run(&s, &model, pass("7", 0.93, "roundel-v5"));
            assert_eq!(model.asked(), 0, "the vision model was not called");
            let a = &out.analysis;
            assert_eq!(a.race_number.as_deref(), Some("7"));
            assert_eq!(a.number_source.as_deref(), Some("entry"));
            assert!((a.number_conf - 0.93).abs() < 1e-9);
            assert_eq!(a.make.as_deref(), Some("Ford"));
            assert_eq!(a.model.as_deref(), Some("Mustang S650"));
            assert_eq!(a.team.as_deref(), Some("Team Alpha"));
            assert_eq!(a.driver.as_deref(), Some("Ann Ash, Ben Birch"));
            assert_eq!(a.sponsors, ["Mobil 1", "Optus"]);
            assert!(a.is_competition && a.team_corroborated);
            assert_eq!(out.vlm_attempts, 0);
            assert!(out.vlm_reply.is_null() && out.vlm_prompt.is_none());
            let report = out.fast_path.as_ref().unwrap();
            assert!(report.taken);
            assert_eq!(report.code, "taken");
            assert!(out.trace.iter().any(|l| l.starts_with("fast path taken")));
            // The stored attributes say so, and the list's own reconcile agrees.
            let attrs =
                stored_attributes(&out.read, &out.extra, &out.analysis, out.entries.as_deref());
            assert_eq!(attrs["fast_path"], true);
            assert_eq!(attrs["fast_path_why"], "taken");
            assert_eq!(attrs["entry"], "confirmed");
            assert_eq!(attrs["make"], "Ford");
            assert!(attrs.get("entry_conflict").is_none());
        }

        #[test]
        fn a_low_confidence_number_falls_back_to_the_model() {
            let model = FakeModel::start();
            let s = settings(&model, "low");
            let out = run(&s, &model, pass("7", 0.6, "roundel-v5"));
            assert_eq!(model.asked(), 1);
            let report = out.fast_path.as_ref().unwrap();
            assert!(!report.taken);
            assert_eq!(report.code, "low_confidence");
            assert_ne!(out.analysis.number_source.as_deref(), Some("entry"));
            assert_eq!(out.vlm_attempts, 1);
            // The threshold is the setting's.
            let model = FakeModel::start();
            let s = Settings {
                entry_fast_path_confidence: 0.5,
                ..settings(&model, "low")
            };
            let out = run(&s, &model, pass("7", 0.6, "roundel-v5"));
            assert_eq!(model.asked(), 0);
            assert!(out.fast_path.unwrap().taken);
        }

        #[test]
        fn a_number_not_in_the_list_falls_back_to_the_model() {
            let model = FakeModel::start();
            let s = settings(&model, "unlisted");
            let out = run(&s, &model, pass("123", 0.99, "roundel-v5"));
            assert_eq!(model.asked(), 1);
            assert_eq!(out.fast_path.unwrap().code, "not_listed");
        }

        #[test]
        fn a_duplicate_number_falls_back_unless_the_group_settles_it() {
            let model = FakeModel::start();
            let s = settings(&model, "dup");
            let out = run(&s, &model, pass("10", 0.99, "roundel-v5"));
            assert_eq!(model.asked(), 1);
            assert_eq!(out.fast_path.unwrap().code, "ambiguous");

            let model = FakeModel::start();
            let s = Settings {
                entry_group: "Group C".into(),
                ..settings(&model, "dup")
            };
            let out = run(&s, &model, pass("10", 0.99, "roundel-v5"));
            assert_eq!(model.asked(), 0);
            assert_eq!(out.analysis.team.as_deref(), Some("Team Delta"));
            assert_eq!(out.analysis.driver.as_deref(), Some("Eli East"));
            // The group travels with the read, so a later reconcile picks the
            // same car and not the first row for number 10.
            let attrs =
                stored_attributes(&out.read, &out.extra, &out.analysis, out.entries.as_deref());
            assert_eq!(attrs["entry_group"], "Group C");
            assert_eq!(attrs["team"], "Team Delta");
        }

        #[test]
        fn an_earlier_make_that_contradicts_the_entry_falls_back() {
            let model = FakeModel::start();
            let s = settings(&model, "conflict");
            let mut p = pass("7", 0.99, "roundel-v5");
            p.analysis.make = Some("Holden".into());
            let out = run(&s, &model, p);
            assert_eq!(model.asked(), 1);
            let report = out.fast_path.unwrap();
            assert_eq!(report.code, "conflict");
            assert!(report.detail.contains("Holden"));
        }

        #[test]
        fn the_setting_turns_it_off_and_no_list_means_no_fast_path() {
            let model = FakeModel::start();
            let s = Settings {
                entry_fast_path: false,
                ..settings(&model, "off")
            };
            let out = run(&s, &model, pass("7", 0.99, "roundel-v5"));
            assert_eq!(model.asked(), 1);
            assert_eq!(out.fast_path.unwrap().code, "off");

            let model = FakeModel::start();
            let s = Settings {
                entry_list: String::new(),
                ..settings(&model, "none")
            };
            let out = run(&s, &model, pass("7", 0.99, "roundel-v5"));
            assert_eq!(model.asked(), 1);
            assert!(out.fast_path.is_none());
        }

        #[test]
        fn the_fast_path_changes_nothing_when_the_model_is_off() {
            let model = FakeModel::start();
            let s = Settings {
                use_vlm: false,
                ..settings(&model, "novlm")
            };
            let out = run(&s, &model, pass("7", 0.99, "roundel-v5"));
            assert_eq!(model.asked(), 0);
            assert!(out.fast_path.is_none(), "nothing to skip");
            assert_eq!(out.analysis.team.as_deref(), Some("Team Alpha"));
        }
    }
}
