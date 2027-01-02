//! The engine's command surface, typed.
//!
//! The frontend sends `{action, args}`. It is parsed once, here, into a
//! [`Command`], so a missing or malformed argument is one clear error and every
//! handler receives what it needs rather than a bag of JSON.

use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};

fn positive<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
    let n = i64::deserialize(d)?;
    if n > 0 {
        Ok(n)
    } else {
        Err(serde::de::Error::custom("must be a positive id"))
    }
}

fn positive_all<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<i64>, D::Error> {
    let ids = Vec::<i64>::deserialize(d)?;
    if ids.iter().all(|n| *n > 0) {
        Ok(ids)
    } else {
        Err(serde::de::Error::custom("every id must be positive"))
    }
}

fn positive_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    match Option::<i64>::deserialize(d)? {
        Some(n) if n <= 0 => Err(serde::de::Error::custom("must be a positive id")),
        other => Ok(other),
    }
}

fn yes() -> bool {
    true
}

/// Tells a field that was left out (leave the value alone) from one sent as
/// `null` (clear it): `None` absent, `Some(None)` null, `Some(Some(v))` a value.
fn present<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Some(Option::<T>::deserialize(d)?))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobArgs {
    #[serde(deserialize_with = "positive")]
    pub job_id: i64,
}

/// `cover`: the album card's picture. `full` asks for the cached loupe view
/// (a full preview JPEG) when one exists; the thumbnail is always the fallback.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverArgs {
    #[serde(deserialize_with = "positive")]
    pub job_id: i64,
    #[serde(default)]
    pub full: bool,
}

/// `scan_feed`: the newest results of an album's run, in the order they were
/// finished. `kinds` keeps some of `photo`, `number`, `moment` and `name` (none
/// named: all of them), `after` is the `last` of the read before, and `limit` is
/// capped by the engine. `earlier` lets an album whose run left no notes answer
/// from its tables.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanFeedArgs {
    #[serde(deserialize_with = "positive")]
    pub job_id: i64,
    #[serde(default)]
    pub kinds: Vec<String>,
    #[serde(default)]
    pub after: u64,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default = "yes")]
    pub earlier: bool,
}

/// `taste_rank`: score every frame's cached preview, unless it already has a
/// score -- `force` rescores the whole album.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TasteArgs {
    #[serde(deserialize_with = "positive")]
    pub job_id: i64,
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageArgs {
    #[serde(deserialize_with = "positive")]
    pub image_id: i64,
}

#[derive(Debug, Deserialize)]
pub struct KeyArgs {
    pub key: String,
}

/// What to hold, or to let go on: the running scan, or the reading of this
/// album when it runs by itself.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HoldArgs {
    pub job_id: Option<i64>,
}

/// Which assets to install. Empty (or absent) means everything missing; a
/// non-empty list installs exactly those manifest ids and nothing else.
#[derive(Debug, Default, Deserialize)]
pub struct InstallModelsArgs {
    #[serde(default)]
    pub ids: Vec<String>,
}

/// Which reader pack to remove from this PC. The pack id is never shown.
#[derive(Debug, Deserialize)]
pub struct RemovePackArgs {
    pub pack: String,
}

/// Which size of which built-in model to remove ("Remove the other size").
#[derive(Debug, Deserialize)]
pub struct ModelSizeArgs {
    /// `spotter` or `decider`.
    pub model: String,
    /// `best` or `small`.
    pub size: String,
}

/// Which offered model update to install: its id from the `updates` snapshot.
#[derive(Debug, Deserialize)]
pub struct ModelUpdateArgs {
    pub id: String,
}

#[derive(Debug, Deserialize)]
pub struct PlateArgs {
    pub plate: String,
}

/// A folder that may be imported.
#[derive(Debug, Deserialize)]
pub struct FolderArgs {
    pub root: String,
    #[serde(default = "yes")]
    pub recursive: bool,
    /// Only these photos (absolute paths) are looked at, not the folder's
    /// whole listing: how a Lightroom collection or selection is filled in.
    /// Empty means the folder as usual.
    #[serde(default)]
    pub only: Vec<String>,
}

/// Start a new album (`root`) or resume an unfinished one (`jobId`).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanArgs {
    #[serde(default)]
    pub stage: ScanStage,
    #[serde(default = "yes")]
    pub recursive: bool,
    pub job_id: Option<i64>,
    pub root: Option<String>,
    pub profile: Option<String>,
    pub label: Option<String>,
    pub read_plates: Option<bool>,
    pub read_numbers: Option<bool>,
    /// The shoot type for a *new* album: stored on that album's own settings,
    /// never written back to the global defaults.
    pub scan_profile: Option<String>,
    /// Blur strictness for a new album: `strict`, `moderate` or `lenient`.
    pub blur_strictness: Option<String>,
    /// Burst gap in seconds for a new album.
    pub burst_gap: Option<f64>,
    /// Grouping for a new album: every frame its own stack, no keeper.
    #[serde(default)]
    pub grouping_stacks: Option<bool>,
    /// Grouping for a new album: "off", "gentle", "normal" or "eager".
    #[serde(default)]
    pub grouping_sensitivity: Option<String>,
    /// Grouping for a new album: seconds that count as a pause (0 disables it).
    #[serde(default)]
    pub grouping_pause: Option<f64>,
    #[serde(default)]
    pub grouping_keep_pans: Option<bool>,
    /// Grouping for a new album: join look-alike neighbouring bursts a few
    /// seconds apart.
    #[serde(default)]
    pub grouping_merge: Option<bool>,
    #[serde(default)]
    pub grouping_focus_anchor: Option<bool>,
    /// What a *new* album's scan should do: "both", "cull" or "identify".
    /// Left out (as a resume does) keeps the saved default.
    #[serde(default)]
    pub workflow_mode: Option<String>,
    /// What a *new* album's identify lane works on: "keepers" (the effective
    /// keeper -- a hand pick, or the engine's suggestion when the burst has no
    /// hand pick; the default) or "everything". Left out (as a resume does)
    /// keeps the saved default.
    #[serde(default)]
    pub identify_scope: Option<String>,
    /// The import sheet's one XMP tick, written into this album's own settings:
    /// a star rating, a pick colour label, and the pick keyword while scanning.
    /// Left out keeps the saved defaults.
    #[serde(default)]
    pub write_rating: Option<bool>,
    #[serde(default)]
    pub write_label: Option<bool>,
    #[serde(default)]
    pub mark_burst_picks: Option<bool>,
    /// The gate the scan uses before it starts its write pass. The import
    /// sheet sets it with the same tick, so "nothing is written" is literal.
    #[serde(default)]
    pub auto_apply: Option<bool>,
    /// This run writes nothing into the source files, whatever the album's
    /// own `auto_apply` says: the card workflow, where the files stay as the
    /// camera left them and only an explicit Export writes later. Stored
    /// with the unfinished run (`native_read_only_run`) so a stop, a
    /// restart, the queue and a watched-folder batch keep the promise;
    /// cleared when that run finishes.
    #[serde(default)]
    pub read_only: Option<bool>,
    /// Detector and reader switches for the *new* album (`profile::Feature`
    /// keys to booleans); a missing key follows the shoot type.
    #[serde(default)]
    pub overrides: Option<Map<String, Value>>,
    /// Photos of the folder that stay out of the album, each from the folder
    /// down with `/` between, as `folder_photos` names them.
    #[serde(default)]
    pub leave_out: Vec<String>,
    /// This album came from Lightroom: the source's name, kept on the album
    /// so its finished scan writes a results package for the plug-in.
    #[serde(default)]
    pub lightroom_origin: Option<String>,
    /// Only these photos (absolute paths) are imported, never the rest of
    /// the folder: how a Lightroom collection or selection is scanned.
    /// The list is kept on the album so a later import of the same folder
    /// does not pull in the photos Lightroom never sent.
    #[serde(default)]
    pub only_photos: Vec<String>,
}

/// `copy_picks`: copy the original files of these frames of one album to a
/// folder the photographer chose, keeping each file's place from the album
/// root down. Nothing is overwritten and no source file is touched.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CopyPicksArgs {
    #[serde(deserialize_with = "positive")]
    pub job_id: i64,
    pub destination: String,
    #[serde(default, deserialize_with = "positive_all")]
    pub ids: Vec<i64>,
}

/// Identify an album. `scope` overrides the album's `identify_scope` for this
/// run only: "keepers" or "everything".
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdentifyArgs {
    #[serde(deserialize_with = "positive")]
    pub job_id: i64,
    #[serde(default)]
    pub scope: Option<String>,
    /// Read only the subjects nobody has read yet. The incremental run the
    /// review screen offers after a redetect or a re-import; absent reads every
    /// unaccepted subject again.
    #[serde(default)]
    pub only_new: bool,
}

/// Mark every unread subject in an album as read without asking a model to
/// read it: the album counts as identified as it stands.
pub type SkipIdentifyArgs = JobArgs;

/// The pipeline stages a manual rerun can name, in the order the scan runs them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RerunStage {
    Detect,
    Rate,
    Identify,
    Moments,
    Pick,
    TagAngles,
    ReadPlates,
}

/// Run one stage again on an album that is already scanned, without redoing the
/// whole album. `full` and `scope` apply to `identify` only: by default a rerun
/// reads just the subjects nobody has read yet (the incremental run), and `full`
/// reads every unaccepted subject again.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RerunStageArgs {
    #[serde(deserialize_with = "positive")]
    pub job_id: i64,
    pub stage: RerunStage,
    #[serde(default)]
    pub full: bool,
    #[serde(default)]
    pub scope: Option<String>,
}

/// One stage of one album, for the run controls. `stage` is the wire id from
/// the progress snapshot (`identify:vision`, `group`, …).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StagePauseArgs {
    #[serde(deserialize_with = "positive")]
    pub job_id: i64,
    pub stage: String,
    /// `true` (the default) parks the stage at its next unit boundary; `false`
    /// resumes it.
    #[serde(default)]
    pub paused: Option<bool>,
}

/// Mark a stage skipped. `skip: false` clears the skip without running it.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StageSkipArgs {
    #[serde(deserialize_with = "positive")]
    pub job_id: i64,
    pub stage: String,
    #[serde(default)]
    pub skip: Option<bool>,
}

/// Run one stage again on a finished album, through the established rerun
/// guards. `full` applies to identify: it reads every unaccepted subject again
/// instead of only the unread ones.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StageRerunArgs {
    #[serde(deserialize_with = "positive")]
    pub job_id: i64,
    pub stage: String,
    #[serde(default)]
    pub full: bool,
}

/// The explicit accept of the Decision stage's type suggestion. Only the
/// vision reads still to come use the accepted type.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptTypeSuggestionArgs {
    #[serde(deserialize_with = "positive")]
    pub job_id: i64,
    pub r#type: String,
}

/// `mark`'s dealer-tag counterpart: confirm or override one frame's
/// experimental dealership shot angle, or clear it with `tag: null`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetDealerTagArgs {
    #[serde(deserialize_with = "positive")]
    pub image_id: i64,
    #[serde(default, deserialize_with = "present")]
    pub tag: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    pub side: Option<Option<String>>,
    #[serde(default)]
    pub confirmed: Option<bool>,
}

/// Save album-level single-vehicle metadata for a dealership stock album.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetDealerCarInfoArgs {
    #[serde(deserialize_with = "positive")]
    pub job_id: i64,
    pub info: conrod_core::dealer::DealerCarInfo,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarkArgs {
    #[serde(deserialize_with = "positive")]
    pub image_id: i64,
    /// 0-5 to set, `null` to clear, absent to leave alone.
    #[serde(default, deserialize_with = "present")]
    pub stars: Option<Option<i64>>,
    pub rejected: Option<bool>,
    pub picked: Option<bool>,
}

/// Hand edits to one vehicle's fields; a field left out is untouched, `null` clears it.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditArgs {
    #[serde(deserialize_with = "positive")]
    pub detection_id: i64,
    #[serde(default, deserialize_with = "present")]
    pub make: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    pub model: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    pub colour: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    pub team: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    pub driver: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    pub country: Option<Option<String>>,
    /// Digits only once stored; `number` is accepted as the Python name for it.
    #[serde(
        default,
        deserialize_with = "present",
        alias = "number",
        alias = "race_number"
    )]
    pub race_number: Option<Option<String>>,
    /// Letters and digits, upper-cased, once stored.
    #[serde(default, deserialize_with = "present")]
    pub plate: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    #[serde(alias = "plate_state")]
    pub plate_state: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    #[serde(alias = "body_type")]
    pub body_type: Option<Option<String>>,
    /// The whole list as it should now stand; blanks and repeats are dropped.
    #[serde(default, deserialize_with = "present")]
    pub sponsors: Option<Option<Vec<String>>>,
    pub rejected: Option<bool>,
    pub bystander: Option<bool>,
    /// A hand edit counts as a review unless it says otherwise.
    #[serde(default = "yes")]
    pub reviewed: bool,
    /// 1-5 sets the hand star; 0 or `null` hands the frame back to the measured
    /// rating; absent leaves it. (`mark` differs: there 0 is a deliberate zero.)
    #[serde(default, deserialize_with = "present")]
    pub stars: Option<Option<i64>>,
}

/// One change applied to many detections at once.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BulkArgs {
    #[serde(deserialize_with = "positive_all")]
    pub ids: Vec<i64>,
    /// Digits are kept; an empty result clears the number.
    pub number: Option<String>,
    pub rejected: Option<bool>,
    pub bystander: Option<bool>,
    pub reviewed: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenameArgs {
    #[serde(deserialize_with = "positive")]
    pub job_id: i64,
    /// Blank or `null` goes back to the folder name.
    pub label: Option<String>,
}

/// What Conrod will do for a shoot type: the summary the type picker shows.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetPolicyArgs {
    pub preset: String,
    /// The album's (or sheet's) own switches, by feature key.
    #[serde(default)]
    pub overrides: Map<String, Value>,
    /// An album's own copy of the photographer's defaults (its
    /// `user_defaults`). Without one (the import sheet), the profile in the
    /// global settings gives what a new album would take.
    #[serde(default)]
    pub user_defaults: Option<Map<String, Value>>,
}

/// Switch one detector or reader on or off for an album; `value: null`
/// goes back to the shoot type's default.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureArgs {
    #[serde(deserialize_with = "positive")]
    pub job_id: i64,
    pub feature: String,
    #[serde(default)]
    pub value: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateJobSettingsArgs {
    #[serde(deserialize_with = "positive")]
    pub job_id: i64,
    pub patch: Map<String, Value>,
}

/// `recull`: what the current reject line would do to an album, or do it.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecullArgs {
    #[serde(deserialize_with = "positive")]
    pub job_id: i64,
    /// False only counts; true moves the frames.
    #[serde(default)]
    pub apply: bool,
    /// Go back to the line the album had before its last change.
    #[serde(default)]
    pub restore: bool,
}

/// One album, or every album when `jobId` is left out.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumScope {
    #[serde(default, deserialize_with = "positive_opt")]
    pub job_id: Option<i64>,
}

/// What to drop from the cache; nothing is dropped unless asked for.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheClearArgs {
    /// Cached files that belong to no album any more.
    #[serde(default)]
    pub orphaned: bool,
    /// Every full-size preview; they are pulled from the originals again on demand.
    #[serde(default)]
    pub previews: bool,
    /// The previews of this one album only.
    #[serde(default, deserialize_with = "positive_opt")]
    pub job_id: Option<i64>,
}

impl EditArgs {
    /// The attribute fields that were sent, with their new value (`None` clears).
    pub fn changes(&self) -> Vec<(&'static str, Option<&str>)> {
        [
            ("make", &self.make),
            ("model", &self.model),
            ("colour", &self.colour),
            ("team", &self.team),
            ("driver", &self.driver),
            ("country", &self.country),
            ("race_number", &self.race_number),
            ("plate", &self.plate),
            ("plate_state", &self.plate_state),
            ("body_type", &self.body_type),
        ]
        .into_iter()
        .filter_map(|(key, value)| value.as_ref().map(|v| (key, v.as_deref())))
        .collect()
    }
}

#[derive(Debug, Deserialize)]
pub struct KnownArgs {
    pub plate: String,
    #[serde(default)]
    pub old_plate: Option<String>,
    pub make: Option<String>,
    pub model: Option<String>,
    pub colour: Option<String>,
    pub team: Option<String>,
    pub race_number: Option<String>,
    pub driver: Option<String>,
    pub country: Option<String>,
    /// What an entry holds beside the fields a photographer fills in: left out,
    /// it stays as it is.
    pub body_type: Option<String>,
    pub sponsors: Option<String>,
    pub embedding: Option<String>,
    pub aliases: Option<String>,
}

/// `provider_models`: ask a provider which models its key can call.
#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProviderModelsArgs {
    pub provider: String,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub api_key: String,
    /// The model already chosen on the card, for model checks that verify it
    /// (the moment lane's free-text services). Ignored by a plain list.
    #[serde(default)]
    pub model: String,
}

#[derive(Debug, Deserialize, Default)]
pub struct OllamaModelsArgs {
    #[serde(default)]
    pub host: Option<String>,
}

/// `openrouter_check`: validate an OpenRouter key without spending a model call.
#[derive(Debug, Deserialize, Default)]
pub struct OpenRouterCheckArgs {
    #[serde(default)]
    pub key: String,
}

/// `openCodeCheck`: validate an OpenCode key against its model list, without
/// spending a model call, and say whether JEV is listed.
#[derive(Debug, Deserialize, Default)]
pub struct OpenCodeCheckArgs {
    #[serde(default)]
    pub key: String,
}

/// What a bench item is claimed to be; a blank field is skipped when scoring.
#[derive(Debug, Deserialize, Default)]
pub struct BenchTruth {
    pub make: Option<String>,
    pub model: Option<String>,
    pub colour: Option<String>,
    pub number: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct BenchItem {
    pub path: String,
    pub sharp: bool,
    #[serde(default)]
    pub truth: BenchTruth,
}

#[derive(Debug, Deserialize)]
pub struct BenchModel {
    /// `VlmService::id` of the server to run on.
    pub service_id: String,
    /// The model to run on that server.
    pub model: String,
}

/// `bench_pick`: how many photos, and which are on the page already.
#[derive(Debug, Deserialize)]
pub struct BenchPickArgs {
    #[serde(default = "ten")]
    pub count: usize,
    #[serde(default)]
    pub without: Vec<i64>,
}

fn ten() -> usize {
    10
}

#[derive(Debug, Deserialize)]
pub struct BenchRunArgs {
    pub items: Vec<BenchItem>,
    pub models: Vec<BenchModel>,
}

/// `lightroom_export`: write an album's verdicts to `bridge\out`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LightroomExportArgs {
    #[serde(deserialize_with = "positive")]
    pub job_id: i64,
    #[serde(default)]
    pub car_collections: Option<bool>,
}

/// `lightroom_pending`: which bridge folder to list. `in` is the default.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LightroomPendingArgs {
    pub dir: Option<String>,
}

/// `import_marks`: bring stars, flags and colour labels from Lightroom Classic,
/// Greycard or darktable into `catalog_*`, safely merging into Conrod's marks.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportMarksArgs {
    #[serde(deserialize_with = "positive")]
    pub job_id: i64,
    pub source: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub overwrite: bool,
}

/// `apply_catalog_marks`: merge already-imported `catalog_*` marks into Conrod.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyCatalogMarksArgs {
    #[serde(deserialize_with = "positive")]
    pub job_id: i64,
    #[serde(default)]
    pub overwrite: bool,
}

/// `presets_keep`: copy an external preset into Conrod's own preset library.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetsKeepArgs {
    pub id: String,
    #[serde(default)]
    pub replace: bool,
}

/// `presets_add_to`: install a preset into Lightroom or Greycard, or save a
/// `.dtstyle` copy to import into darktable.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetsAddToArgs {
    pub id: String,
    pub target: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub replace: bool,
}

/// `presets_list`: every preset on offer (Conrod's library and each photo
/// program's own), which programs can apply each, whether each program is
/// ready, the preset the album remembers and its picked/keeper counts.
/// `jobId` ties it to an album; without one there is no remembered preset
/// and the counts are zero.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetsListArgs {
    #[serde(default, deserialize_with = "positive_opt")]
    pub job_id: Option<i64>,
}

/// `presets_import`: bring preset files (and folders, searched recursively)
/// into Conrod's own library. `replace` writes over a library preset of the
/// same name with different content instead of reporting a conflict.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetsImportArgs {
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub replace: bool,
}

/// `presets_remove`: take one preset out of Conrod's own library, by the id
/// `presets_list` gave it. A program's own presets are refused.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetsRemoveArgs {
    pub id: String,
}

/// `preset_apply`: lay one preset over an album's photos with one photo
/// program. An explicit ask only; nothing in the import or scan ever applies
/// a preset. `presetId` is an id from `presets_list`; `program` is a program
/// id from the same answer. `scope` is "keepers" (every suggested keeper,
/// the default), "picked" (the hand picks), "selected" (exactly `imageIds`)
/// or "single" (the one `imageId`); a missing scope follows
/// `imageId`/`imageIds` when one is given, else keepers. `includeEdited`
/// (default false) also applies to photos that already carry an edit.
/// `remember` stores the preset on the album.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetApplyArgs {
    #[serde(deserialize_with = "positive")]
    pub job_id: i64,
    pub preset_id: String,
    pub program: String,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default, deserialize_with = "positive_all")]
    pub image_ids: Vec<i64>,
    #[serde(default, deserialize_with = "positive_opt")]
    pub image_id: Option<i64>,
    #[serde(default)]
    pub include_edited: bool,
    #[serde(default)]
    pub remember: bool,
}

/// `lightroom_requests_ack`: the taken request files the window acted on.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LightroomAckArgs {
    #[serde(default)]
    pub files: Vec<String>,
}

/// `lightroom_import`: the plugin's packages, or an `.lrcat` path instead.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LightroomImportArgs {
    #[serde(deserialize_with = "positive")]
    pub job_id: i64,
    /// An absolute path to a Lightroom Classic catalog, read read-only.
    #[serde(default)]
    pub catalog: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", content = "args", rename_all = "snake_case")]
pub enum Command {
    Bootstrap {},
    Health {},
    Status {},
    /// Where start-up is: the running step and the finished ones (the splash reads it).
    StartupStatus {},
    /// What one album's scan is doing now: running, queued, or how it ended.
    ScanStatus(JobArgs),
    Jobs {},
    Review(JobArgs),
    /// What an import of this folder would find. Starts nothing.
    FolderPhotos(FolderArgs),
    /// Folders with photos beside the library's albums. Starts nothing.
    ImportPlaces {},
    Scan(ScanArgs),
    Pause(HoldArgs),
    ResumeScan(HoldArgs),
    Stop {},
    /// Take one album out of the wait-for-its-turn list.
    Unqueue(JobArgs),
    DeleteJob(JobArgs),
    Identify(IdentifyArgs),
    Identified(JobArgs),
    /// Accept the album's identifications as they stand: every unread subject
    /// is marked read without a model call, so Review opens instead.
    SkipIdentify(JobArgs),
    ProviderModels(ProviderModelsArgs),
    /// The moment lane's model list: only decision-capable, photo-capable
    /// models the service itself offers (OpenRouter keeps free text).
    DecisionModels(ProviderModelsArgs),
    #[serde(rename = "openrouter_check", alias = "open_router_check")]
    OpenRouterCheck(OpenRouterCheckArgs),
    #[serde(
        rename = "openCodeCheck",
        alias = "opencode_check",
        alias = "open_code_check"
    )]
    OpenCodeCheck(OpenCodeCheckArgs),
    Write(WriteArgs),
    /// What that would put into each file. Touches no photo.
    WritePreview(WritePreviewArgs),
    CancelOperation(KeyArgs),
    /// Install missing models. Empty `ids` = everything missing (the Setup
    /// card's button); named ids install exactly those assets (a card row's
    /// Download button), never the whole set.
    InstallModels(InstallModelsArgs),
    /// Remove one installed reader pack's two files and their parts.
    RemovePack(RemovePackArgs),
    /// Remove the size of a built-in model that is not in use, to free disk.
    RemoveModelSize(ModelSizeArgs),
    /// Look for newer builds of Conrod's own models now, in the background.
    CheckModelUpdates {},
    /// Download, verify and switch to one offered model update.
    InstallModelUpdate(ModelUpdateArgs),
    /// Live, disk-truth model rows + the install in flight, for the AI card.
    ModelsStatus {},
    /// Developer overrides: the effective model per slot, its source, warnings.
    ModelOverrides {},
    /// The decision model card: install state, VRAM, quantization.
    DeciderStatus {},
    InstallDecider {},
    SaveSettings(Map<String, Value>),
    Mark(MarkArgs),
    SetDealerTag(SetDealerTagArgs),
    SetDealerCarInfo(SetDealerCarInfoArgs),
    EditDetection(EditArgs),
    Preview(ImageArgs),
    Known {},
    ExportKnown {},
    ImportKnown(CsvArgs),
    SeedKnown(AlbumScope),
    ImportEntries(CsvArgs),
    SaveKnown(KnownArgs),
    DeleteKnown(PlateArgs),
    DeleteAllKnown {},
    // Album operations (see API.md).
    Rescore(JobArgs),
    Rescan(JobArgs),
    PickKeepers(JobArgs),
    /// Read the camera's autofocus area for every RAW of the album, then rate
    /// and group the frames the detector missed by it.
    FocusPoints(JobArgs),
    /// Run the detector again over the frames it found nothing in, at a one-off
    /// lower bar, for the subjects it missed.
    Redetect(JobArgs),
    /// Measure each frame's composition -- where the subject sits, how the
    /// frame balances, how busy the background is and whether a leading line
    /// runs into it -- from its thumbnail.
    Composition(JobArgs),
    /// Hide the extra imports of one shot (the same frame under two or three
    /// names) from bursts, picks, counts and writes.
    CollapseCopies(JobArgs),
    /// Show the copies `collapse_copies` hid again, then regroup the album.
    RestoreCopies(JobArgs),
    /// Score every frame's cached preview with the learned taste head. A sort
    /// signal only: it never changes a pick.
    TasteRank(TasteArgs),
    Group(JobArgs),
    /// The old name for `group`, kept so an older window still works.
    Regroup(JobArgs),
    /// Put the current reject line on a scanned album and re-decide the cull
    /// from the stored scores, without reading a photo.
    Recull(RecullArgs),
    /// The album's reject line beside the library's.
    RejectLine(JobArgs),
    /// Run one pipeline stage again on a finished album, on demand: detect,
    /// rate, identify, moments or pick. Only that stage runs; the rest stays.
    RerunStage(RerunStageArgs),
    /// Hold one stage at its next unit boundary, or resume it.
    StagePause(StagePauseArgs),
    /// Mark one stage skipped, with its plain one-line consequence.
    StageSkip(StageSkipArgs),
    /// Run one stage again by its wire id, through the same guards as a rerun.
    StageRerun(StageRerunArgs),
    /// Accept the Decision stage's type suggestion for this album.
    AcceptTypeSuggestion(AcceptTypeSuggestionArgs),
    BulkEdit(BulkArgs),
    RenameJob(RenameArgs),
    UpdateJobSettings(UpdateJobSettingsArgs),
    /// What Conrod will do for a shoot type, with the given overrides.
    PresetPolicy(PresetPolicyArgs),
    /// Per-album detector / reader switch.
    SetFeature(FeatureArgs),
    Summary(JobArgs),
    /// The shoot's own statistics card: what was used, how it was exposed,
    /// what the cull measured. Backfills an old album's shot columns first.
    ShootStats(JobArgs),
    /// The same numbers for the whole library: every album's frames, space,
    /// keepers and quality, with gear and exposure only from the albums whose
    /// frames all record them.
    GlobalStats {},
    Cover(CoverArgs),
    Filling(JobArgs),
    CacheInfo {},
    CacheClear(CacheClearArgs),
    ResetIdentifications(AlbumScope),
    ResetDetections(AlbumScope),
    ResetRatings(AlbumScope),
    /// Return one album to the state just after import: every detection and
    /// measurement goes, the frames stay and go back to pending. The job id is
    /// required (one album only), unlike the other resets.
    ResetAlbum(AlbumScope),
    ResetAll {},
    OllamaModels(OllamaModelsArgs),
    WatchStatus {},
    SetWatch(WatchArgs),
    BenchPick(BenchPickArgs),
    BenchRun(BenchRunArgs),
    /// Per-stage worker counts, their documented caps and whether a change
    /// applies live (none do: every pool is sized when the scan starts).
    WorkerLimits {},
    DescribeImage {
        path: String,
    },
    /// Write the album's verdicts to `bridge\out` for the Conrod Bridge plugin.
    LightroomExport(LightroomExportArgs),
    /// Packages waiting in the bridge (`dir`: "in" by default, or "out").
    LightroomPending(LightroomPendingArgs),
    /// Apply Lightroom's flags from `bridge\in`, or from a `.lrcat` when given.
    LightroomImport(LightroomImportArgs),
    /// Import stars, flags and labels from Lightroom, Greycard or darktable
    /// with safe merge into Conrod's own marks.
    ImportMarks(ImportMarksArgs),
    /// Merge already-imported `catalog_*` marks into Conrod's own marks.
    ApplyCatalogMarks(ApplyCatalogMarksArgs),
    /// Consume the version-2 Lightroom requests waiting in `bridge\in`
    /// (import, open, results), oldest first, and say which albums from
    /// Lightroom have results ready. Taken requests wait in `in\.taken\`
    /// until `lightroom_requests_ack` confirms the window acted on them.
    LightroomRequests {},
    /// The window confirms it acted on these taken requests (the `file`
    /// names `lightroom_requests` returned): file them away in `done\`.
    LightroomRequestsAck(LightroomAckArgs),
    /// Is the Conrod Bridge plug-in installed, current, and is Lightroom open?
    LightroomPluginStatus {},
    /// Copy the bundled plug-in into Lightroom Classic's Modules folder.
    InstallLightroomPlugin {},
    /// Remove only Conrod's plug-in folder from Lightroom's Modules folder.
    RemoveLightroomPlugin {},
    /// What is here of the photo programs Conrod works with: Lightroom found or
    /// asked for in the settings, and the parts of Greycard.
    Programs {},
    /// Open a photo or a folder in Greycard.
    OpenInGreycard {
        path: String,
    },
    /// Open a photo or a folder in Lightroom Classic, Greycard, or darktable.
    OpenInProgram {
        program: String,
        path: String,
    },
    /// Every preset on offer, the photo programs and their readiness, the
    /// album's remembered one, and the album's picked/keeper counts.
    PresetsList(PresetsListArgs),
    /// Bring preset files or folders into Conrod's own preset library.
    PresetsImport(PresetsImportArgs),
    /// Take one preset out of Conrod's own library.
    PresetsRemove(PresetsRemoveArgs),
    /// Copy an external preset (Lightroom, Greycard, darktable) into Conrod's own library.
    PresetsKeep(PresetsKeepArgs),
    /// Install a preset into Lightroom or Greycard, or save a `.dtstyle` copy for darktable.
    PresetsAddTo(PresetsAddToArgs),
    /// Lay one preset over a scope of the album's photos with one program,
    /// in the background. Explicit only: the scan never applies a preset.
    PresetApply(PresetApplyArgs),
    /// Copy the original files of the named picks to a chosen folder.
    CopyPicks(CopyPicksArgs),
    /// What one pipeline step has produced so far, for the Scan page's live feed.
    ScanFeed(ScanFeedArgs),
}

impl Command {
    /// Parse the wire format. A missing `args` is the same as none.
    pub fn parse(action: &str, args: Value) -> Result<Command, String> {
        let args = if args.is_null() {
            Value::Object(Map::new())
        } else {
            args
        };
        serde_json::from_value(serde_json::json!({"action": action, "args": args}))
            .map_err(|e| format!("{action}: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn install_models_parses_empty_and_named_ids_and_models_status_parses() {
        let Ok(Command::InstallModels(a)) = Command::parse("install_models", json!({})) else {
            panic!()
        };
        assert!(a.ids.is_empty(), "no ids means everything missing");
        let Ok(Command::InstallModels(a)) = Command::parse("install_models", Value::Null) else {
            panic!()
        };
        assert!(a.ids.is_empty());
        let Ok(Command::InstallModels(a)) = Command::parse(
            "install_models",
            json!({"ids": ["Qwen3VL-8B-Instruct-Q4_K_M.gguf", "mmproj-Qwen3VL-8B-Instruct-F16.gguf"]}),
        ) else {
            panic!()
        };
        assert_eq!(a.ids.len(), 2, "a Download installs exactly its own assets");
        assert!(matches!(
            Command::parse("models_status", json!({})),
            Ok(Command::ModelsStatus {})
        ));
        let Ok(Command::RemovePack(a)) = Command::parse("remove_pack", json!({"pack": "vehicles"}))
        else {
            panic!()
        };
        assert_eq!(a.pack, "vehicles");
        assert!(Command::parse("remove_pack", json!({})).is_err());
        let Ok(Command::RemoveModelSize(a)) = Command::parse(
            "remove_model_size",
            json!({"model": "spotter", "size": "best"}),
        ) else {
            panic!()
        };
        assert_eq!((a.model.as_str(), a.size.as_str()), ("spotter", "best"));
        let missing = Command::parse("remove_model_size", json!({"model": "spotter"}));
        assert!(missing.is_err());
        assert!(matches!(
            Command::parse("check_model_updates", Value::Null),
            Ok(Command::CheckModelUpdates {})
        ));
        let Ok(Command::InstallModelUpdate(a)) = Command::parse(
            "install_model_update",
            json!({"id": "spotter:newer:v5-q8_0:abc"}),
        ) else {
            panic!()
        };
        assert_eq!(a.id, "spotter:newer:v5-q8_0:abc");
        assert!(Command::parse("install_model_update", json!({})).is_err());
        assert!(matches!(
            Command::parse("openrouter_check", json!({"key": "sk-test"})),
            Ok(Command::OpenRouterCheck(_))
        ));
        assert!(matches!(
            Command::parse("openCodeCheck", json!({"key": "oc-test"})),
            Ok(Command::OpenCodeCheck(_))
        ));
        assert!(matches!(
            Command::parse("opencode_check", json!({"key": "oc-test"})),
            Ok(Command::OpenCodeCheck(_))
        ));
    }

    #[test]
    fn the_lightroom_bridge_commands_parse_their_arguments() {
        let Ok(Command::LightroomExport(a)) =
            Command::parse("lightroom_export", json!({"jobId": 7}))
        else {
            panic!()
        };
        assert_eq!(a.job_id, 7);
        assert!(Command::parse("lightroom_export", json!({})).is_err());
        assert!(Command::parse("lightroom_export", json!({"jobId": 0})).is_err());

        let Ok(Command::LightroomPending(a)) = Command::parse("lightroom_pending", json!({}))
        else {
            panic!()
        };
        assert_eq!(a.dir, None, "the reader defaults to in");
        let Ok(Command::LightroomPending(a)) =
            Command::parse("lightroom_pending", json!({"dir": "out"}))
        else {
            panic!()
        };
        assert_eq!(a.dir.as_deref(), Some("out"));

        let Ok(Command::LightroomImport(a)) =
            Command::parse("lightroom_import", json!({"jobId": 7}))
        else {
            panic!()
        };
        assert_eq!((a.job_id, a.catalog), (7, None));
        let Ok(Command::LightroomImport(a)) = Command::parse(
            "lightroom_import",
            json!({"jobId": 7, "catalog": "C:\\Photos\\Lightroom.lrcat"}),
        ) else {
            panic!()
        };
        assert_eq!(a.catalog.as_deref(), Some("C:\\Photos\\Lightroom.lrcat"));
        assert!(Command::parse("lightroom_import", json!({"jobId": 0})).is_err());

        assert!(matches!(
            Command::parse("lightroom_plugin_status", json!({})),
            Ok(Command::LightroomPluginStatus {})
        ));
        assert!(matches!(
            Command::parse("install_lightroom_plugin", Value::Null),
            Ok(Command::InstallLightroomPlugin {})
        ));
        assert!(matches!(
            Command::parse("remove_lightroom_plugin", json!({})),
            Ok(Command::RemoveLightroomPlugin {})
        ));
    }

    #[test]
    fn the_stage_control_commands_parse_their_wire_shape() {
        let Ok(Command::StagePause(a)) = Command::parse(
            "stage_pause",
            json!({"jobId": 7, "stage": "identify:vision"}),
        ) else {
            panic!()
        };
        assert_eq!((a.job_id, a.stage.as_str()), (7, "identify:vision"));
        assert_eq!(a.paused, None, "pause is the default; none means pause");
        let Ok(Command::StagePause(a)) = Command::parse(
            "stage_pause",
            json!({"jobId": 7, "stage": "group", "paused": false}),
        ) else {
            panic!()
        };
        assert_eq!(a.paused, Some(false), "the same command resumes");

        let Ok(Command::StageSkip(a)) =
            Command::parse("stage_skip", json!({"jobId": 7, "stage": "identify:ocr"}))
        else {
            panic!()
        };
        assert_eq!(a.skip, None);
        let Ok(Command::StageRerun(a)) =
            Command::parse("stage_rerun", json!({"jobId": 7, "stage": "pick"}))
        else {
            panic!()
        };
        assert_eq!((a.job_id, a.stage.as_str(), a.full), (7, "pick", false));
        assert!(Command::parse("stage_skip", json!({"jobId": 0, "stage": "pick"})).is_err());

        let Ok(Command::AcceptTypeSuggestion(a)) = Command::parse(
            "accept_type_suggestion",
            json!({"jobId": 7, "type": "sport-rodeo"}),
        ) else {
            panic!()
        };
        assert_eq!((a.job_id, a.r#type.as_str()), (7, "sport-rodeo"));
        assert!(Command::parse("accept_type_suggestion", json!({"jobId": 7})).is_err());
    }

    #[test]
    fn the_wire_format_parses_and_bad_arguments_say_which() {
        assert!(matches!(
            Command::parse("status", json!({})),
            Ok(Command::Status {})
        ));
        assert!(matches!(
            Command::parse("status", Value::Null),
            Ok(Command::Status {})
        ));
        let Ok(Command::Review(a)) = Command::parse("review", json!({"jobId": 4})) else {
            panic!()
        };
        assert_eq!(a.job_id, 4);
        let err = Command::parse("review", json!({"jobId": 0})).unwrap_err();
        assert!(err.contains("review") && err.contains("positive"), "{err}");
        assert!(Command::parse("nope", json!({}))
            .unwrap_err()
            .contains("nope"));
        assert!(Command::parse("mark", json!({}))
            .unwrap_err()
            .contains("imageId"));
        let Ok(Command::Scan(scan)) = Command::parse(
            "scan",
            json!({"root":"C:\\\\Photos", "readPlates":false, "readNumbers":true}),
        ) else {
            panic!()
        };
        assert_eq!(
            (scan.read_plates, scan.read_numbers),
            (Some(false), Some(true))
        );
        // The library-wide card takes no arguments, like `status`.
        assert!(matches!(
            Command::parse("global_stats", json!({})),
            Ok(Command::GlobalStats {})
        ));
        assert!(matches!(
            Command::parse("global_stats", Value::Null),
            Ok(Command::GlobalStats {})
        ));
    }

    #[test]
    fn a_scan_carries_the_sheets_grouping_choices_in_camel_case() {
        let Ok(Command::Scan(scan)) = Command::parse(
            "scan",
            json!({
                "root": "C:\\\\Photos",
                "groupingStacks": false,
                "groupingSensitivity": "eager",
                "groupingPause": 0.0,
                "groupingKeepPans": false,
                "groupingMerge": false,
                "groupingFocusAnchor": false,
            }),
        ) else {
            panic!()
        };
        assert_eq!(scan.grouping_stacks, Some(false));
        assert_eq!(scan.grouping_sensitivity.as_deref(), Some("eager"));
        assert_eq!(scan.grouping_pause, Some(0.0));
        assert_eq!(scan.grouping_keep_pans, Some(false));
        assert_eq!(scan.grouping_merge, Some(false));
        assert_eq!(scan.grouping_focus_anchor, Some(false));

        // The sheet may send none of them: absent is None, not a default.
        let Ok(Command::Scan(scan)) = Command::parse(
            "scan",
            json!({"root": "C:\\\\Photos", "groupingSensitivity": "off"}),
        ) else {
            panic!()
        };
        assert_eq!(scan.grouping_sensitivity.as_deref(), Some("off"));
        assert_eq!(scan.grouping_stacks, None);
        assert_eq!(scan.grouping_pause, None);
        assert_eq!(scan.grouping_keep_pans, None);
        assert_eq!(scan.grouping_merge, None);
        assert_eq!(scan.grouping_focus_anchor, None);
        // Settings keys are snake_case on the wire only as JSON patch keys; a
        // scan takes the camelCase arg names.
        let Ok(Command::Scan(scan)) = Command::parse(
            "scan",
            json!({"root": "C:\\\\Photos", "grouping_pause": 1.0}),
        ) else {
            panic!()
        };
        assert_eq!(scan.grouping_pause, None);
    }

    #[test]
    fn a_scan_carries_the_albums_workflow_mode_in_camel_case() {
        for word in ["both", "cull", "identify"] {
            let Ok(Command::Scan(scan)) = Command::parse(
                "scan",
                json!({"root": "C:\\\\Photos", "workflowMode": word}),
            ) else {
                panic!()
            };
            assert_eq!(scan.workflow_mode.as_deref(), Some(word));
        }
        // Missing keeps None: a new album then keeps the stored default.
        let Ok(Command::Scan(scan)) = Command::parse("scan", json!({"root": "C:\\\\Photos"}))
        else {
            panic!()
        };
        assert_eq!(scan.workflow_mode, None);
        // The settings key spelling is not a scan arg.
        let Ok(Command::Scan(scan)) = Command::parse(
            "scan",
            json!({"root": "C:\\\\Photos", "workflow_mode": "cull"}),
        ) else {
            panic!()
        };
        assert_eq!(scan.workflow_mode, None);
    }

    #[test]
    fn a_scan_carries_the_albums_identify_scope_in_camel_case() {
        for word in ["keepers", "everything"] {
            let Ok(Command::Scan(scan)) = Command::parse(
                "scan",
                json!({"root": "C:\\\\Photos", "identifyScope": word}),
            ) else {
                panic!()
            };
            assert_eq!(scan.identify_scope.as_deref(), Some(word));
        }
        // Missing keeps None: a new album then keeps the stored default.
        let Ok(Command::Scan(scan)) = Command::parse("scan", json!({"root": "C:\\\\Photos"}))
        else {
            panic!()
        };
        assert_eq!(scan.identify_scope, None);
        // The settings key spelling is not a scan arg.
        let Ok(Command::Scan(scan)) = Command::parse(
            "scan",
            json!({"root": "C:\\\\Photos", "identify_scope": "everything"}),
        ) else {
            panic!()
        };
        assert_eq!(scan.identify_scope, None);

        // The identify command's own scope is optional, and absent is None.
        let Ok(Command::Identify(a)) = Command::parse("identify", json!({"jobId": 3})) else {
            panic!()
        };
        assert_eq!(a.job_id, 3);
        assert_eq!(a.scope, None);
        let Ok(Command::Identify(a)) =
            Command::parse("identify", json!({"jobId": 3, "scope": "everything"}))
        else {
            panic!()
        };
        assert_eq!(a.scope.as_deref(), Some("everything"));
    }

    #[test]
    fn absent_null_and_a_value_are_three_different_things() {
        let Ok(Command::Mark(a)) = Command::parse("mark", json!({"imageId": 1})) else {
            panic!()
        };
        assert_eq!(a.stars, None);
        let Ok(Command::Mark(a)) = Command::parse("mark", json!({"imageId": 1, "stars": null}))
        else {
            panic!()
        };
        assert_eq!(a.stars, Some(None));
        let Ok(Command::Mark(a)) = Command::parse("mark", json!({"imageId": 1, "stars": 0})) else {
            panic!()
        };
        assert_eq!(a.stars, Some(Some(0)));

        let Ok(Command::EditDetection(a)) = Command::parse(
            "edit_detection",
            json!({"detectionId": 2, "plate": "ABC123", "team": null}),
        ) else {
            panic!()
        };
        assert_eq!(a.changes(), vec![("team", None), ("plate", Some("ABC123"))]);
    }

    #[test]
    fn an_edit_carries_the_legacy_field_names_and_keeps_its_defaults() {
        let Ok(Command::EditDetection(a)) = Command::parse(
            "edit_detection",
            json!({"detectionId": 3, "number": "#12", "sponsors": ["Shell", " shell ", ""], "stars": 0}),
        ) else {
            panic!()
        };
        assert_eq!(a.race_number, Some(Some("#12".into())));
        assert_eq!(a.stars, Some(Some(0)));
        assert!(a.reviewed, "a hand edit is a review unless it says not");
        assert_eq!(a.rejected, None);
        assert_eq!(a.sponsors.as_ref().unwrap().as_ref().unwrap().len(), 3);
        let Ok(Command::EditDetection(a)) = Command::parse(
            "edit_detection",
            json!({"detectionId": 3, "stars": null, "reviewed": false, "bystander": true}),
        ) else {
            panic!()
        };
        assert_eq!(a.stars, Some(None));
        assert!(!a.reviewed);
        assert_eq!(a.bystander, Some(true));
    }

    #[test]
    fn album_operations_parse_and_refuse_bad_ids() {
        let Ok(Command::BulkEdit(a)) = Command::parse(
            "bulk_edit",
            json!({"ids": [4, 9], "number": "77", "rejected": true}),
        ) else {
            panic!()
        };
        assert_eq!(
            (a.ids, a.number.as_deref(), a.rejected),
            (vec![4, 9], Some("77"), Some(true))
        );
        assert!(Command::parse("bulk_edit", json!({"ids": [4, 0]})).is_err());
        assert!(Command::parse("bulk_edit", json!({})).is_err());
        assert!(matches!(
            Command::parse("regroup", json!({"jobId": 2})),
            Ok(Command::Regroup(_))
        ));
        assert!(matches!(
            Command::parse("group", json!({"jobId": 2})),
            Ok(Command::Group(_))
        ));
        assert!(Command::parse("rescore", json!({})).is_err());
        assert!(matches!(
            Command::parse("rescan", json!({"jobId": 2})),
            Ok(Command::Rescan(_))
        ));
        assert!(Command::parse("rescan", json!({})).is_err());
        let Ok(Command::TasteRank(taste)) =
            Command::parse("taste_rank", json!({"jobId": 2, "force": true}))
        else {
            panic!()
        };
        assert_eq!((taste.job_id, taste.force), (2, true));
        let Ok(Command::TasteRank(taste)) = Command::parse("taste_rank", json!({"jobId": 2}))
        else {
            panic!()
        };
        assert!(!taste.force, "a plain run only fills in what is missing");
        assert!(Command::parse("taste_rank", json!({})).is_err());
        let Ok(Command::RenameJob(a)) =
            Command::parse("rename_job", json!({"jobId": 1, "label": null}))
        else {
            panic!()
        };
        assert_eq!(a.label, None);
    }

    #[test]
    fn a_stage_rerun_names_one_stage_and_defaults_to_incremental_identify() {
        for (word, stage) in [
            ("detect", RerunStage::Detect),
            ("rate", RerunStage::Rate),
            ("identify", RerunStage::Identify),
            ("moments", RerunStage::Moments),
            ("pick", RerunStage::Pick),
        ] {
            let Ok(Command::RerunStage(a)) =
                Command::parse("rerun_stage", json!({"jobId": 3, "stage": word}))
            else {
                panic!("stage {word} should parse")
            };
            assert_eq!(a.job_id, 3);
            assert_eq!(a.stage, stage);
            assert!(
                !a.full,
                "identify defaults to reading only the new subjects"
            );
            assert_eq!(a.scope, None);
        }
        let Ok(Command::RerunStage(a)) = Command::parse(
            "rerun_stage",
            json!({"jobId": 3, "stage": "identify", "full": true, "scope": "everything"}),
        ) else {
            panic!()
        };
        assert!(a.full);
        assert_eq!(a.scope.as_deref(), Some("everything"));
        assert!(
            Command::parse("rerun_stage", json!({"jobId": 3})).is_err(),
            "stage is required"
        );
        assert!(Command::parse("rerun_stage", json!({"jobId": 3, "stage": "group"})).is_err());
        assert!(Command::parse("rerun_stage", json!({"jobId": 0, "stage": "pick"})).is_err());
    }

    #[test]
    fn resets_and_cache_clears_default_to_nothing_and_everything_respectively() {
        let Ok(Command::ResetDetections(a)) = Command::parse("reset_detections", json!({})) else {
            panic!()
        };
        assert_eq!(a.job_id, None);
        let Ok(Command::ResetIdentifications(a)) =
            Command::parse("reset_identifications", json!({"jobId": 5}))
        else {
            panic!()
        };
        assert_eq!(a.job_id, Some(5));
        assert!(Command::parse("reset_detections", json!({"jobId": 0})).is_err());
        let Ok(Command::ResetAlbum(a)) = Command::parse("reset_album", json!({"jobId": 7})) else {
            panic!()
        };
        assert_eq!(a.job_id, Some(7), "the album is the whole point");
        assert!(Command::parse("reset_album", json!({"jobId": 0})).is_err());
        let Ok(Command::ResetAlbum(a)) = Command::parse("reset_album", json!({})) else {
            panic!()
        };
        assert_eq!(a.job_id, None, "the handler refuses a missing album");
        let Ok(Command::CacheClear(a)) = Command::parse("cache_clear", json!({})) else {
            panic!()
        };
        assert!(!a.orphaned && !a.previews && a.job_id.is_none());
        let Ok(Command::CacheClear(a)) =
            Command::parse("cache_clear", json!({"orphaned": true, "jobId": 2}))
        else {
            panic!()
        };
        assert!(a.orphaned && !a.previews && a.job_id == Some(2));
        assert!(matches!(
            Command::parse("reset_all", Value::Null),
            Ok(Command::ResetAll {})
        ));
    }

    #[test]
    fn greycard_commands_parse_cleanly() {
        assert!(matches!(
            Command::parse("programs", Value::Null),
            Ok(Command::Programs {})
        ));
        let Ok(Command::OpenInGreycard { path }) =
            Command::parse("open_in_greycard", json!({"path": "/photos/IMG_0001.CR3"}))
        else {
            panic!("expected OpenInGreycard");
        };
        assert_eq!(path, "/photos/IMG_0001.CR3");
        assert!(Command::parse("open_in_greycard", json!({})).is_err());
    }

    #[test]
    fn preset_commands_parse_their_arguments() {
        let Ok(Command::PresetsList(a)) = Command::parse("presets_list", json!({"jobId": 4}))
        else {
            panic!("expected PresetsList");
        };
        assert_eq!(a.job_id, Some(4));
        let Ok(Command::PresetsList(a)) = Command::parse("presets_list", Value::Null) else {
            panic!("expected PresetsList");
        };
        assert_eq!(a.job_id, None, "no album: no remembered preset");
        assert!(Command::parse("presets_list", json!({"jobId": 0})).is_err());

        let Ok(Command::PresetsImport(a)) = Command::parse(
            "presets_import",
            json!({"paths": ["/presets/a.xmp", "/presets/racing"], "replace": true}),
        ) else {
            panic!("expected PresetsImport");
        };
        assert_eq!(a.paths, vec!["/presets/a.xmp", "/presets/racing"]);
        assert!(a.replace);
        let Ok(Command::PresetsImport(a)) = Command::parse("presets_import", json!({})) else {
            panic!("expected PresetsImport");
        };
        assert!(a.paths.is_empty() && !a.replace, "both default off");

        let Ok(Command::PresetsRemove(a)) =
            Command::parse("presets_remove", json!({"id": "xmp:abc"}))
        else {
            panic!("expected PresetsRemove");
        };
        assert_eq!(a.id, "xmp:abc");
        assert!(Command::parse("presets_remove", json!({})).is_err());

        let Ok(Command::PresetApply(a)) = Command::parse(
            "preset_apply",
            json!({
                "jobId": 4, "presetId": "xmp:abc", "program": "greycard",
                "scope": "picked", "includeEdited": true, "remember": true
            }),
        ) else {
            panic!("expected PresetApply");
        };
        assert_eq!(a.job_id, 4);
        assert_eq!(a.preset_id, "xmp:abc");
        assert_eq!(a.program, "greycard");
        assert_eq!(a.scope.as_deref(), Some("picked"));
        assert!(a.include_edited && a.remember);
        assert!(a.image_ids.is_empty() && a.image_id.is_none());

        // A bare ask: keepers, edited files skipped, nothing remembered.
        let Ok(Command::PresetApply(a)) = Command::parse(
            "preset_apply",
            json!({"jobId": 4, "presetId": "gcp:abc", "program": "greycard"}),
        ) else {
            panic!("expected PresetApply");
        };
        assert_eq!(a.scope, None);
        assert!(!a.include_edited && !a.remember, "both default off");

        // The selection scopes carry their photo ids.
        let Ok(Command::PresetApply(a)) = Command::parse(
            "preset_apply",
            json!({"jobId": 4, "presetId": "xmp:abc", "program": "lightroom", "scope": "selected", "imageIds": [3, 9]}),
        ) else {
            panic!("expected PresetApply");
        };
        assert_eq!(a.image_ids, vec![3, 9]);
        let Ok(Command::PresetApply(a)) = Command::parse(
            "preset_apply",
            json!({"jobId": 4, "presetId": "xmp:abc", "program": "darktable", "scope": "single", "imageId": 7}),
        ) else {
            panic!("expected PresetApply");
        };
        assert_eq!(a.image_id, Some(7));

        assert!(Command::parse("preset_apply", json!({"jobId": 4})).is_err());
        assert!(Command::parse(
            "preset_apply",
            json!({"presetId": "xmp:abc", "program": "greycard"})
        )
        .is_err());
        assert!(Command::parse(
            "preset_apply",
            json!({"jobId": 0, "presetId": "xmp:abc", "program": "greycard"})
        )
        .is_err());
        assert!(Command::parse(
            "preset_apply",
            json!({"jobId": 4, "presetId": "xmp:abc", "program": "greycard", "imageIds": [3, 0]})
        )
        .is_err());
        assert!(Command::parse(
            "preset_apply",
            json!({"jobId": 4, "presetId": "xmp:abc", "program": "greycard", "imageId": 0})
        )
        .is_err());
        // The unreleased Greycard-only names are replaced, not aliased.
        assert!(Command::parse("greycard_presets", json!({})).is_err());
        assert!(Command::parse("greycard_apply_preset", json!({})).is_err());
    }

    #[test]
    fn copy_picks_and_a_read_only_scan_parse_their_wire_shape() {
        let Ok(Command::CopyPicks(a)) = Command::parse(
            "copy_picks",
            json!({"jobId": 7, "destination": "/picks", "ids": [3, 9]}),
        ) else {
            panic!("expected CopyPicks");
        };
        assert_eq!((a.job_id, a.destination.as_str()), (7, "/picks"));
        assert_eq!(a.ids, vec![3, 9]);
        assert!(Command::parse(
            "copy_picks",
            json!({"jobId": 7, "destination": "/picks", "ids": [0]})
        )
        .is_err());
        assert!(
            Command::parse("copy_picks", json!({"jobId": 0, "destination": "/picks"})).is_err()
        );
        assert!(Command::parse("copy_picks", json!({"jobId": 7})).is_err());
        let Ok(Command::Scan(scan)) =
            Command::parse("scan", json!({"root": "C:\\\\Photos", "readOnly": true}))
        else {
            panic!("expected Scan");
        };
        assert_eq!(scan.read_only, Some(true));
        let Ok(Command::Scan(scan)) = Command::parse("scan", json!({"root": "C:\\\\Photos"}))
        else {
            panic!("expected Scan");
        };
        assert_eq!(scan.read_only, None, "absent is not a read-only run");

        let Ok(Command::SetDealerCarInfo(a)) = Command::parse(
            "set_dealer_car_info",
            json!({"jobId": 3, "info": {"plate": "ABC123", "odometerKm": "45000"}}),
        ) else {
            panic!("expected SetDealerCarInfo");
        };
        assert_eq!(a.job_id, 3);
        assert_eq!(a.info.plate, "ABC123");
        assert_eq!(a.info.odometer_km, "45000");

        let Ok(Command::RerunStage(r)) =
            Command::parse("rerun_stage", json!({"jobId": 3, "stage": "tag_angles"}))
        else {
            panic!("expected RerunStage");
        };
        assert_eq!(r.stage, RerunStage::TagAngles);
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchArgs {
    pub active: bool,
    #[serde(default, deserialize_with = "positive_opt")]
    pub job_id: Option<i64>,
    pub path: Option<String>,
    pub recursive: Option<bool>,
    pub interval: Option<f64>,
}

#[derive(Debug, Deserialize)]
pub struct CsvArgs {
    pub csv: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScanStage {
    Index,
    #[default]
    Cull,
    Identify,
    All,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteArgs {
    #[serde(deserialize_with = "positive")]
    pub job_id: i64,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub embed_in_raw: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WritePreviewArgs {
    #[serde(deserialize_with = "positive")]
    pub job_id: i64,
    /// Look into the files as well, for what a write would change in them.
    #[serde(default = "yes")]
    pub compare: bool,
}
