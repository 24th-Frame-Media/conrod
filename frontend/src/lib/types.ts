import { t, tx } from './i18n.mjs';
export type Job = {
  id: number; label: string; root: string; status: string; total: number; done: number; copies?: number;
  created_at: number; scan_profile?: string; include_people?: boolean; settings_json?: string | null; burst_gap?: number;
  /** Engine shoot-type suggestion for an `auto` album; shown for confirmation, never applied silently. */
  shoot_type_suggested?: string | null;
  shoot_type_confidence?: number | null;
  shoot_type_accepted?: string | null;
  /** Frames the scan could not read. A `done_errors` album opens in Review and offers a retry. */
  errors?: number;
  /** Up to three `name: reason` lines for the errors, for the album card. */
  error_samples?: string[];
  /** The first identify stage a Continue would do real work in (`identify:ocr` or `identify:vision`), or null. */
  identify_resume_stage?: string | null;
};
export type Frame = {
  id: number; path: string; status: string; thumb_path: string | null; preview_path: string | null;
  width: number; height: number; rating: number | null; manual_stars: number | null; rejected: number; picked: number;
  /** The colour label read back from Lightroom Classic (`images.catalog_label`), when an import has run. */
  catalog_label?: string | null;
  burst_key: number | null; dupe_key?: number | null; burst_pick?: number | null; error: string | null;
  /** Keep-together set (bracket / focus / interval): one stack, never culled alone. */
  set_id?: number | null;
  set_kind?: 'bracket' | 'focus' | 'interval' | null;
  /** Measured exposure: a flag, and `dark_frame` is the only exposure cull. */
  exposure_verdict?: 'ok' | 'highlights' | 'shadows' | 'dark' | null;
  highlight_clip?: number | null;
  shadow_clip?: number | null;
  dark_frame?: number | null;
  /** The frame's own fault: nothing in it in focus, or blown / crushed beyond recovery. Caps its rating. */
  flaw?: 'blurred' | 'obstructed' | 'overexposed' | 'underexposed' | null;
  /** Level, only where the preset asks: property, interiors, landscape. */
  tilt_deg?: number | null;
  converge_deg?: number | null;
  level_verdict?: 'level' | 'tilted' | 'keystone' | 'unknown' | null;
  /** The camera's autofocus area, as fractions 0..1 of the upright photo; null when the payload has none. */
  af_x1?: number | null;
  af_y1?: number | null;
  af_x2?: number | null;
  af_y2?: number | null;
  /** The edge-blur rating inside that area, 0..1: the subject the camera focused on. */
  af_sharpness?: number | null;
  /** Expression across the frame's faces, 0..1; null without the models. */
  eye_open_min?: number | null;
  smile_max?: number | null;
  /** Learned taste, 0..1: a sort signal inside a burst, never a pick. Null until `taste_rank` runs. */
  taste?: number | null;
  /** Rodeo/equestrian only: how much the animal is rearing under its rider. */
  buck_score?: number | null;
  /** What the moment judge saw in the frame (JSON: tags with probabilities); null until judged. */
  moments?: string | null;
  /** Composition, measured on demand: where the subject sits and what the frame reads as. Null until `composition` runs. */
  comp_placement?: number | null;
  comp_mode?: 'centre' | 'thirds' | 'phi' | null;
  /** -1 heavy left .. 1 heavy right. */
  comp_balance_x?: number | null;
  /** -1 top .. 1 bottom. */
  comp_balance_y?: number | null;
  comp_symmetry?: number | null;
  /** 0..1, 1 = busiest background. */
  comp_clutter?: number | null;
  /** How many leading lines the frame reads as, 0..7. */
  comp_lines?: number | null;
  comp_subject_share?: number | null;
  /** EXIF shot data, read with the file (or backfilled on the first `shoot_stats`); null when absent. */
  camera?: string | null;
  lens?: string | null;
  iso?: number | null;
  /** Bytes on disk. */
  file_size?: number | null;
  /** Seconds: 0.001 is 1/1000. */
  exposure_time?: number | null;
  /** EV, signed. */
  exposure_bias?: number | null;
  f_number?: number | null;
  /** Millimetres. */
  focal_length?: number | null;
  /** Metres. */
  focus_distance?: number | null;
  /** Epoch seconds, in local time when displayed. */
  taken_at?: number | null;
};
export type Detection = {
  rejected?: number; bystander?: number; stars?: number | null;
  id: number; image_id: number; cls: string; x1: number; y1: number; x2: number; y2: number;
  sharpness: number; panning: number; number: string | null; plate: string | null;
  crop_path?: string | null;
  rating?: number | null; rating_verdict?: string | null; sharp_end?: string | null;
  cull_reason: string | null; attributes: string | null; burst_pick: number; region_type: string | null;
  /** When Identify read this subject, or Skip accepted it unread; null means nobody has read it yet. */
  read_at?: number | null;
  /** NIMA technical quality, 0..1; null when the model is off or absent. */
  quality?: number | null;
  /** Framing of this subject's box; `framing_score` ranks the keeper where the preset applies. */
  cut_sides?: number | null;
  subject_frac?: number | null;
  lead_room?: number | null;
  framing_score?: number | null;
  reviewed?: number; group_key?: number | null; group_size?: number | null; group_agreement?: number | null;
  known_match?: KnownVehicle & { similarity?: number };
  known_person_match?: { name: string; country?: string; similarity?: number };
};
export type Task = { id: number; label: string; detail: string; state: string; done: number; total: number; elapsed?: number; eta: number | null; error: string | null };
export type Status = {
  revision?: number; tasks: Task[]; log: string[]; activeJob: number | null; operations: string[];
  /** Albums waiting their turn, first to run first. They start when the running scan ends. */
  queue?: number[];
  /** The scan that just ended: frames it could not read, with a few `name: reason` lines. */
  scan?: { job: number; errors: number; error_samples: string[] } | null;
  /** Newer builds of Conrod's own models waiting to be installed (the Settings dot). */
  modelUpdates?: number;
};

/** The one status chip shared by the flowchart, badge and jobs dropdown. */
export type JobChip = { word: string; state: string; tone: string; progress: number | null };
/** A row in the TitleBar jobs dropdown, derived from the single run snapshot. */
export type DropdownJob = { id: number; label: string; chip: JobChip };
/** A failed stage, with a plain reason, for the failed node + retry banner. */
export type StageFailure = { id: string; label: string; reason: string };
export type ScanFailureShape = { jobId?: number | null; label?: string; title?: string; message?: string; detail?: string; args?: unknown; raw?: string; [k: string]: unknown };

/**
 * Normalized run snapshot produced by `buildRunSnapshot` from engine `status`
 * and live events (hydrate-then-live). Screens read from this single model
 * stage-agnostically without inventing stages, workers, or statuses.
 */
export type RunSnapshot = {
  activeJob: number | null;
  /** The SCAN is paused (Pause / Resume scan). A parked stage never sets this. */
  paused: boolean;
  /** Stage ids parked by a stage pause (`identify:decision`, ...); Resume them with the stage control. */
  parkedStages: string[];
  view: { state: string; source?: string; progress?: ScanProgress | null; errors?: number; errorSamples?: string[]; resumeStage?: string | null; paused?: boolean; terminal?: boolean; queuePosition?: number | null };
  progress: ScanProgress | null;
  stages: PipelineStage[];
  workers: PipelineWorker[];
  counters: { done: number; total: number; fraction: number | null; stage: string | null };
  runActive: boolean;
  badge: JobChip;
  jobs: DropdownJob[];
  failedStages: StageFailure[];
  error: ScanFailureShape | null;
  now: number;
  stallMs: number;
  /** View model for the run surface (flowchart nodes, disabled steps, controls,
   *  VRAM fit, type suggestion, and toggles) derived from this snapshot. See surface.mjs. */
  surface?: any;
};

/** GPU VRAM fit metadata for local decision and vision models. */
export type IdentifyVram = {
  cardBytes: number;
  decisionBytes: number;
  visionBytes: number;
  fitsBoth: boolean;
  /** The card can hold the local reader; true when no built-in reader is wanted. */
  visionFits: boolean;
  /** The card can hold the on-PC decision model; true when it is not wanted. */
  decisionFits: boolean;
  mode: 'concurrent' | 'serial';
};

/** The `scan_status` answer for one album: what its scan is doing now, snapshot or not. */
export type ScanStatus = {
  state: 'running' | 'queued' | 'done' | 'done_errors' | 'stopped' | 'error';
  paused: boolean;
  /** The live snapshot while the scan runs; null once it ended (the album record is then the summary). */
  progress: ScanProgress | null;
  /** Place in the one-scan line, counting from 1; null unless queued. */
  queue_position: number | null;
  errors: number;
  error_samples: string[];
  /** The stage a resume would continue at (`scan`, `group`, `pick`, `identify`, `taste` or `done`). */
  resume_stage: string | null;
};
export type Review = { frames: Frame[]; detections: Detection[]; tasteHead?: boolean };

/**
 * The `global_stats` command's payload: the whole library's totals, plus gear and exposure
 * gathered only from the albums whose every visible frame has complete shot data.
 */
export type GlobalStats = {
  albums: number;
  complete_albums: number;
  frames: number;
  complete_frames: number;
  copies_hidden: number;
  size_bytes: number;
  cameras: import('./shot.mjs').StatName[];
  lenses: import('./shot.mjs').StatName[];
  most_used: {
    camera?: string | null;
    lens?: string | null;
    f_number?: number | null;
    shutter?: number | null;
    iso?: number | null;
    focal_length?: number | null;
  };
  f_numbers: import('./shot.mjs').StatValue[];
  shutters: import('./shot.mjs').StatValue[];
  isos: import('./shot.mjs').StatValue[];
  focal_lengths: import('./shot.mjs').StatValue[];
  pans: number;
  bursts: number;
  blurred: number;
  soft: number;
  sharp: number;
  af: { frames: number; missing: number; off_subject: number; no_subject: number; soft: number };
  keepers: number;
  rejected: number;
  /** Sum of every timed album's first-to-last frame span, in seconds. */
  shooting_seconds: number;
  /** Per timed album. */
  average_shoot_seconds: number;
  longest_shoot_seconds: number;
  timed_albums: number;
};

export type SettingValue = string | number | boolean | string[];
/** Global defaults; an album's `settings_json` overrides the same keys. */
export type Settings = Record<string, SettingValue> & {
  /** What identification reads; the album's own value wins over this default. */
  identify_scope?: Scope;
  workflow_mode?: string;
  /** Configured execution order for Identify stages: permutation of ['ocr', 'decision', 'vision']. */
  identify_order?: string[];
  /** Allow OCR, Decision, and Vision to run concurrently in parallel. */
  identify_parallel?: boolean;
};
export type ModelInfo = { id?: string; name: string; file: string; ready: boolean; detail?: string; /** Opt-in (the decision model): not counted against the machine when missing. */ optional?: boolean; /** Disk truth: the files are installed (independent of serving/on state). */ downloaded?: boolean; /** False when no trustworthy pinned source exists yet ("not available yet"). */ available?: boolean; /** The manifest assets a Download fetches (the built-in vision row names its two GGUF files). */ assets?: string[]; /** Bytes still missing for this row, and its full size. */ bytes?: number; total_bytes?: number; /** Video memory (bytes) a local model needs free. */ vramBytes?: number; /** Reader pack key (stable, never shown) and what it reads. */ pack?: string; reads?: string[]; published?: boolean; isStock?: boolean; progressId?: string };

/** `models_status`: live local-model rows plus the install in flight (real bytes). */
/** The install tracker: one download in flight, or the last one's failure. */
export type InstallInfo = { id: string; done: number; total: number; error?: string | null };

/** One size of a built-in model (`models_status.sizes.<model>.options`). */
export type ModelSizeOption = {
  size: 'best' | 'small';
  installed: boolean;
  /** The whole download, and what is still missing (a shared file may be on disk). */
  downloadBytes: number;
  missingBytes: number;
  /** Video memory reserved for it. */
  vramBytes: number;
  /** Whether it fits the free video memory; null when no card could be asked. */
  fits: boolean | null;
  /** The install id and progress row (`size:spotter:small`). */
  progressId: string;
};

/** One built-in model's two sizes. */
export type ModelSizeModel = {
  id: 'spotter' | 'decider';
  /** The size in use, null when neither is on this PC. */
  active: 'best' | 'small' | null;
  /** What Automatic would install on this card, and what the setting would. */
  recommended: 'best' | 'small' | null;
  install: 'best' | 'small' | null;
  options: ModelSizeOption[];
};

/** `models_status.sizes`: the `model_size` setting and both models. */
export type ModelSizes = {
  choice: 'auto' | 'best' | 'small';
  freeBytes: number | null;
  spotter: ModelSizeModel;
  decider: ModelSizeModel;
};

/** One file a model update fetches. */
export type ModelUpdateFile = { name: string; role: string; size: number; sha256: string; url: string };

/** A newer build of the Spotter or the Decider that Conrod can install. */
export type ModelUpdate = {
  id: string;
  /** `spotter` or `decider`. */
  model: string;
  kind: 'changed' | 'newer_version' | 'new_variant';
  /** The product name ("Conrod Spotter"). */
  name: string;
  /** `v4-q8_0` tags, before and after. */
  from: string;
  to: string;
  files: ModelUpdateFile[];
  total_bytes: number;
};

export type ModelUpdated = { model: string; name: string; to: string; at: number };

/** The last model update check, as the engine remembers it. */
export type ModelUpdates = {
  /** The daily background check is on (`check_model_updates`). */
  enabled: boolean;
  checking: boolean;
  /** Seconds since 1970 of the last answered check. */
  checkedAt: number | null;
  /** Why the last "Check now" failed. */
  error: string | null;
  updates: ModelUpdate[];
  waiting: number;
  updated: ModelUpdated | null;
};

export type ModelsStatus = {
  rows: ModelInfo[];
  /** Published reader packs, the same rows as `catalogue` filtered. */
  packs?: ModelInfo[];
  /** Every reader in the table, including the ones not out yet (`published:false`). */
  catalogue?: ModelInfo[];
  /** Download row ids waiting their turn ("pack:vehicles"). */
  queue?: string[];
  install: InstallInfo | null;
  /** GPU VRAM fit metadata, recomputed for the current settings. */
  identifyVram?: IdentifyVram | null;
  /** Newer builds of the Spotter and the Decider. */
  updates?: ModelUpdates;
  /** Best quality or Smaller and faster, for each built-in model. */
  sizes?: ModelSizes;
};

/** One developer model override slot, as resolved from the saved settings. */
export type ModelOverrideSlot = {
  model: string | null;
  mmproj?: string | null;
  name?: string | null;
  overridden: boolean;
  prompt_overridden?: boolean;
  warnings: string[];
};

/** `model_overrides`: the effective model per slot and any fallback warnings. */
export type ModelOverrides = {
  vlm: ModelOverrideSlot;
  decider: ModelOverrideSlot;
};

/** The decision model's states: what the DECIDER node and the Settings card say. */
export type DeciderState = 'off' | 'not_installed' | 'installing' | 'no_gpu' | 'no_vram' | 'ready' | 'loading' | 'running' | 'error';
export type DeciderKind = 'choice' | 'noul' | 'score';
export type DeciderAsk = { id: string; kind: DeciderKind; text: string; options: number };
export type DeciderBar = { label: string; p: number };
export type DeciderSaid = { id: string; kind: DeciderKind; text: string; label: string; p: number; bars: DeciderBar[] };
export type DeciderResult = { label: string; thumb: string | null; ms: number; tokens: number; ok: boolean; says: DeciderSaid[] };
/** The payload of the `decider-progress` event. */
export type DeciderLive = {
  state: DeciderState;
  enabled: boolean;
  message: string;
  model: string | null;
  device: string | null;
  /** Requests the GPU takes at once. */
  capacity: number;
  busy: number;
  queued: number;
  done: number;
  errors: number;
  avg_ms: number | null;
  current: { label: string; thumb: string | null; queued: boolean; elapsed_ms: number; asking: DeciderAsk[] } | null;
  /** Newest first. */
  recent: DeciderResult[];
  install: { done: number; total: number } | null;
};
/** Answer of `decider_status`: the Settings card. */
export type DeciderStatus = {
  state: DeciderState;
  enabled: boolean;
  message: string;
  installed: boolean;
  /** Something the model needs is missing: the Install button applies. */
  needs_install: boolean;
  download_bytes: number;
  gpu: { name: string; total: number; free: number } | null;
  /** Video memory (bytes) the model needs free. */
  needs: number;
  install: { done: number; total: number } | null;
};
export type InstallKind = 'flatpak' | 'standard';
export type Bootstrap = {
  jobs: Job[]; settings: Settings; models: ModelInfo[]; status: Status;
  /** false when this desktop has no usable tray icon. */
  tray?: boolean;
  /** GPU VRAM fit metadata emitted at top level by the engine. */
  identifyVram?: IdentifyVram | null;
  /** The last model update check, so the first paint needs no extra call. */
  modelUpdates?: ModelUpdates;
  /** How this copy was installed: Flatpak has its own update path. */
  install_kind?: InstallKind;
  /** `--dev` / `CONROD_DEV=1`: the isolated dev instance. */
  dev?: boolean;
  /** The Vite dev server's address (only meaningful when `dev`). */
  devUrl?: string;
  /** Whether that server answered at start-up; false loads the bundled UI. */
  devServer?: boolean;
  /** Resolved dev data root (an absolute path); the UI displays `~/.conrod-dev`. */
  devHome?: string;
};

/** Everything the dev chrome needs, gathered once from Bootstrap or the mock. */
export type DevInfo = {
  /** Data home as displayed (`~/.conrod-dev`). */
  home: string;
  /** Real folder path for "Open data folder". */
  path: string;
  /** Vite dev server URL. */
  url: string;
  version: string;
  commit: string;
};
/** Live-reload state of the dev server (connected / retrying / bundled fallback). */
export type ReloadState = 'ok' | 'busy' | 'warn';

/** A model a start-up step is about (shown in mono on the splash). */
export type StartupModel = { name: string; file: string; bytes?: number | null };
/** One start-up step the engine ran or is running. `error` shows amber and never blocks the app. */
export type StartupStep = { step: string; label: string; detail: string | null; error: string | null; model: StartupModel | null };
/** Engine start-up so far: the `startup-progress` event and the `startup_status` answer. */
export type StartupStatus = StartupStep & { done: number; total: number; ready: boolean; completed: StartupStep[] };

export const ATTRIBUTE_KEYS = ['plate', 'race_number', 'make', 'model', 'colour', 'team', 'driver', 'country', 'plate_state', 'body_type'] as const;
export type AttributeKey = (typeof ATTRIBUTE_KEYS)[number];
export type Attributes = Partial<Record<AttributeKey, string>> & { colour_hex?: string; sponsors?: string[]; person_name?: string; plate_bbox?: [number, number, number, number]; model_suggested?: boolean; model_evidence?: string; number_source?: string; number_conf?: number; vlm_conf?: number; action?: string[];
  /** What the local make/model classifier answered, when it was sure enough. */
  class_id?: string; class_label?: string; class_make?: string; class_model?: string; class_generation?: string; class_conf?: number; class_source?: string;
  /** How the number stands against the album's entry list (`conrod_core::reconcile`). */
  entry?: 'confirmed' | 'not_listed'; entry_conflict?: string[]; read_make?: string | null; read_model?: string | null; read_team?: string | null; read_driver?: string | null; hand?: string[] };
export type KnownVehicle = { plate: string; old_plate?: string; make?: string; model?: string; colour?: string; team?: string; race_number?: string; driver?: string; country?: string };
export type Page = 'Library' | 'Scan' | 'Identify' | 'Review' | 'Known vehicles' | 'Settings';
export type View = 'all' | 'keepers' | 'undecided' | 'rejected' | 'top3' | 'needsLook';
export type Sort = 'review' | 'best' | 'worst' | 'frame' | 'pick' | 'taste';
/** Which subjects identification reads: the suggested keeper of each burst, or every subject. */
export type Scope = 'keepers' | 'everything';
export type Facet = { kind: import('./facets.mjs').FacetKind; value: string };
export type ScanArgs = { root: string; label: string; profile: string; recursive?: boolean; stage?: 'index' | 'cull' | 'all'; readPlates?: boolean; readNumbers?: boolean; includePeople?: boolean; overrides?: Record<string, boolean>; scanProfile?: string; blurStrictness?: string; burstGap?: number; groupingStacks?: boolean; groupingSensitivity?: string; groupingPause?: number; groupingKeepPans?: boolean; groupingFocusAnchor?: boolean; groupingMerge?: boolean; workflowMode?: string; identifyScope?: Scope; writeRating?: boolean; writeLabel?: boolean; markBurstPicks?: boolean; autoApply?: boolean } | { jobId: number };
export type MarkValues = { stars?: number | null; rejected?: boolean; picked?: boolean };
export type ToastAction = { label: string; onClick: () => void };
export type Toaster = (message: string, options?: { tone?: 'error' | 'ok'; ms?: number; action?: ToastAction }) => void;

export type ProfileOption = { id: string; title: string; /** Shown instead of the group hint when this type is picked. */ hint?: string };
export type ProfileGroup = ProfileOption & {
  hint: string;
  /** Label for the group's own (header) preset, when its real name is not "<group> · general". */
  generalTitle?: string;
  children: readonly ProfileOption[];
};

export const PROFILE_GROUPS: readonly ProfileGroup[] = [
  {
    // Not a shoot type: the album state for "no type chosen yet". The Decision
    // stage samples the frames and suggests one of the 24 groups; accepting it
    // stores a normal preset. It comes first because an import that has not
    // been classified starts here.
    id: 'auto', title: tx('Auto'), hint: tx('No shoot type yet. The decision model suggests one after the scan'), children: [],
  },
  {
    id: 'motorsport', title: tx('Motorsport'), hint: tx('Numbers, pans and moments'), children: [
      { id: 'motorsport-track', title: tx('Track days'), hint: tx('Road cars on a circuit') },
      { id: 'motorsport-rally', title: tx('Rallies'), hint: tx('Stages, service parks, spectators') },
      { id: 'motorsport-bike-road', title: tx('Bike racing'), hint: tx('Road and circuit racing, numbers on the fairing') },
      { id: 'motorsport-bike-dirt', title: tx('Motocross'), hint: tx('Dirt tracks, jumps, mud and dust') },
      { id: 'motorsport-drift', title: tx('Drifting'), hint: tx('Sideways cars, tyre smoke, tandem runs') },
      { id: 'motorsport-drag', title: tx('Drag racing'), hint: tx('Launches, burnouts and the finish line') },
      { id: 'motorsport-burnouts', title: tx('Burnouts'), hint: tx('Smoke, crowds, comps') },
      { id: 'motorsport-bike-stunt', title: tx('Bike stunts'), hint: tx('Wheelies, stoppies and tricks') },
    ],
  },
  {
    id: 'heavy-vehicle', title: tx('Vehicles'), hint: tx('Trucks, buses and heavy gear'), generalTitle: tx('Heavy vehicles'), children: [
      { id: 'motorsport-meet', title: tx('Meet (Cars)'), hint: tx('Parked cars or bikes, owners and badges') },
      { id: 'motorsport-bike-meet', title: tx('Meet (Bikes)'), hint: tx('Parked bikes, owners and badges') },
      { id: 'auto-dealer', title: tx('Dealership stock'), hint: tx('One car at a time, clean and sharp') },
      { id: 'rail', title: tx('Trains'), hint: tx('Locomotives, rolling stock and stations') },
      { id: 'maritime', title: tx('Boats'), hint: tx('Boats, harbours and crews') },
      { id: 'aviation', title: tx('Aviation'), hint: tx('Air shows and spotting') },
    ],
  },
  {
    id: 'portrait', title: tx('Portraits'), hint: tx('People and pets, faces on'), children: [
      { id: 'portrait-group', title: tx('Group photos'), hint: tx('Everyone looking at once') },
      { id: 'portrait-couple', title: tx('Couple photos'), hint: tx('Two people, one moment') },
      { id: 'portrait-pets', title: tx('Pets'), hint: tx('Eyes, play and expression') },
    ],
  },
  {
    id: 'event', title: tx('Events & sport'), hint: tx('Crowds, action, stage and arenas'), children: [
      { id: 'event-shows', title: tx('Live shows (performers)'), hint: tx('Performers, animals and prizes, not car shows') },
      { id: 'event-parties', title: tx('Parties'), hint: tx('Candids and celebrations') },
      { id: 'wedding', title: tx('Weddings'), hint: tx('Couple, guests, expressions') },
      { id: 'concert', title: tx('Concerts'), hint: tx('Stage light, dark frames are fine') },
      { id: 'sport-field', title: tx('Field sports'), hint: tx('Football, rugby, cricket') },
      { id: 'sport-court', title: tx('Court sports'), hint: tx('Basketball, netball, volleyball') },
      { id: 'sport-cycling', title: tx('Cycling'), hint: tx('Riders, bikes and the race') },
      { id: 'sport-action', title: tx('Action sports'), hint: tx('Riders, boards and tricks') },
      { id: 'sport-rodeo', title: tx('Rodeo'), hint: tx('Rider and animal') },
      { id: 'sport-equestrian', title: tx('Equestrian'), hint: tx('Horse and rider') },
    ],
  },
  {
    id: 'mix', title: tx('Mixed'), hint: tx('Street, landscape, wildlife, property'), children: [
      { id: 'street', title: tx('Street'), hint: tx('City life and candid moments') },
      { id: 'landscape', title: tx('Landscape'), hint: tx('Horizon, foreground, sky') },
      { id: 'nature-macro', title: tx('Macro'), hint: tx('Close-ups of insects and small details') },
      { id: 'wildlife-birds', title: tx('Birds'), hint: tx('Animals and birds in flight') },
      { id: 'wildlife-mammals', title: tx('Mammals'), hint: tx('Eyes, movement and behaviour') },
      { id: 'astro', title: tx('Astro'), hint: tx('Stars, meteors, aurora') },
      { id: 'property-listing', title: tx('Property listing'), hint: tx('Rooms and exteriors') },
      { id: 'property-report', title: tx('Condition report'), hint: tx('Every detail, nothing culled for taste') },
    ],
  },
];

export const MIXED_PROFILE = { id: 'mix', title: tx('Mixed'), hint: tx('Global, unspecialised defaults') } as const;

export function profileParent(id: string): string {
  return PROFILE_GROUPS.find((group) => group.id === id || group.children.some((child) => child.id === id))?.id ?? MIXED_PROFILE.id;
}

export function profileLabel(id: string): string {
  if (id === MIXED_PROFILE.id) return MIXED_PROFILE.title;
  for (const group of PROFILE_GROUPS) {
    if (group.id === id) return group.title;
    const child = group.children.find((option) => option.id === id);
    if (child) return t('{group} · {type}', { group: group.title, type: child.title });
  }
  return id;
}

/** One stage node of the scan pipeline (the flowchart on the scan screen). */
export type PipelineStage = {
  /** Any stage id the engine reports; the UI renders whatever it carries (stage-agnostic). */
  id: string;
  label: string;
  /** The model actually loaded: e.g. `yolo11s-960.onnx`, `qwen2.5vl:7b via ollama`. */
  model: string;
  /** Where it runs: `DirectML`, `CPU`, `ollama`. */
  device: string;
  workers_total: number;
  workers_busy: number;
  queue_len: number;
  /** Frames that finished this stage. A frame that failed inside it is in `errors` and no longer in `total`, so `done` reaches `total`. */
  done: number;
  total: number;
  /** Frames that failed inside this stage in this run; absent from older engines. */
  errors?: number;
  rate_per_s: number;
  eta_s: number | null;
  /** Explicit six-word stage lifecycle: pending | running | paused | skipped | done | failed. */
  status?: string;
  /** Legacy stage lifecycle field; a stage that stopped with an error reports `failed`. */
  state?: string;
  failed?: boolean;
  /** A plain reason for a failed stage, surfaced on the failed node and banner. */
  reason?: string | null;
  error?: string | null;
  /** Plain one-line consequence of skipping this stage, emitted by the engine. */
  skip_consequence?: string | null;
};

/** A step a scan lane moves a frame through, in order. See docs/plans/ingest-live-contract.md. */
export type LaneStep = 'read' | 'decode' | 'detect' | 'sharpness' | 'faces' | 'persist';

/** One detection on a lane's frame: class, confidence and a box as fractions (0..1) of the upright frame, [x1, y1, x2, y2]. */
export type LaneBox = { cls: string; conf: number; box: [number, number, number, number] };

/** The frame a scan lane holds right now. Every field but the identity is optional and fills in as the steps finish. */
export type LaneFrame = {
  image_id: number;
  file: string;
  /** Same kind of path as `ScanRecentFrame.thumb_url`; run it through `asset()`. */
  thumb_url?: string;
  step: LaneStep;
  boxes?: LaneBox[];
  /** The autofocus area, [x1, y1, x2, y2] as fractions of the upright frame. */
  af?: [number, number, number, number];
  /** One point, or the union of a focus grid's cells (a depth-of-field map, not a point). Absent means a point. */
  af_kind?: AfKind;
  /** 1..5 */
  stars?: number;
  verdict?: 'sharp' | 'soft' | 'blurred';
  panning?: boolean;
};

export type AfKind = 'point' | 'grid';

/** One worker lane: what that worker is doing this instant. */
export type PipelineWorker = {
  stage: string;
  worker_index: number;
  /** Worker lifecycle state: `working` | `paused` | `done` | `failed` (legacy engines emit `busy` | `waiting` | `idle` | `paused`). */
  state: 'idle' | 'busy' | 'waiting' | 'paused' | 'working' | 'done' | 'failed' | 'stalled';
  /** Why it is waiting: `gpu`/`detector`, `faces`, `lock`, `writer`, `disk`, `ollama` or `paused`; null unless waiting. */
  waiting_for: 'gpu' | 'detector' | 'faces' | 'lock' | 'writer' | 'disk' | 'ollama' | 'paused' | null;
  /** The file name, to show beside a thumbnail. */
  file: string | null;
  step: string | null;
  ms_in_step: number;
  /** A stable lane id (0-based) that survives the lane changing `stage`; without it the card is keyed by stage + worker_index. */
  lane?: number;
  /** Epoch ms of the worker's last report. Past the stall window the UI marks it stalled instead of busy. */
  last_report_at?: number;
  /** The frame this lane holds, with what has been found on it so far. */
  current?: LaneFrame | null;
};

/** A frame that just finished, newest first in `ScanProgress.recent`. */
export type ScanRecentFrame = {
  image_id: number;
  /** The same path `Frame.thumb_path` holds; run it through `asset()` as usual. */
  thumb_url: string;
  subject: string;
  verdict: 'sharp' | 'soft' | 'blurred';
  /** A pan is a flag, not a verdict: a panned car can still be soft. */
  panning?: boolean;
  /** Older payloads folded the pan into the verdict. */
  legacy?: never;
  /** What the frame reads as once identified: a race number or plate. */
  label?: string | null;
  /** The file name; lets a lane find its last finished thumbnail. */
  file?: string;
  /** 1..5 */
  stars?: number;
  boxes?: LaneBox[];
  af?: [number, number, number, number];
  af_kind?: AfKind;
};

export type ScanFound = {
  subjects: number;
  soft: number;
  closed_eyes: number;
  numbers: number;
  plates: number;
  bursts: number;
  keepers: number;
};

/** The payload of the `scan-progress` event, ~4 per second while a scan runs. */
/** The whole scan in weighted work units: the header's bar and time left. */
export type ScanOverall = {
  done: number;
  total: number;
  /** 0..1 across every stage, weighted by each stage's cost per item. */
  fraction: number;
  rate_per_s: number;
  eta_s: number | null;
  /** False until every stage with real throughput is at least 20 items in. */
  eta_confident: boolean;
};

export type ScanProgress = {
  job_id: number;
  /** `done_errors` is a finished scan with frames it could not read. */
  state: 'running' | 'done' | 'done_errors' | 'stopped' | 'error';
  /** The stage the header shows, and its place in `stage_count`. */
  stage: string;
  stage_index: number;
  stage_count: number;
  done: number;
  total: number;
  rate_per_s: number;
  eta_s: number | null;
  recent: ScanRecentFrame[];
  found: ScanFound;
  pipeline: { stages: PipelineStage[]; workers: PipelineWorker[] };
  /** The whole scan, weighted across stages; prefer it over deriving one. */
  overall: ScanOverall;
  /** The drive the photos are on; a slow or network drive is read one photo at a time. Absent from older engines. */
  drive?: ScanDrive | null;
};

/** `scan-progress.drive`: an SSD or card, a spinning hard drive, or a network share. */
export type ScanDrive = 'fast' | 'slow' | 'network';

/** One subject the identify pass is reading, or has just finished reading. */
export type IdentifyStage = 'read' | 'crop' | 'vision' | 'merge' | 'done';

/**
 * `identify-progress` `current` and each `recent` entry: the car, the exact question and reply,
 * the parsed fields, and the trace lines the engine wrote while deciding them.
 */
export type IdentifyItem = {
  detection_id: number;
  image_id: number;
  path: string;
  thumb_path?: string | null;
  preview_path?: string | null;
  crop_path?: string | null;
  stage: IdentifyStage;
  /** The exact prompt sent to the vision model; null when the shoot has no VLM. */
  prompt?: string | null;
  /** The model's raw JSON reply; null when only OCR / the entry list answered. */
  reply?: Record<string, unknown> | null;
  /** Newest first, as the engine wrote them. */
  trace?: string[];
  number: string | null;
  /** `vlm`, `ocr`, `entry`, `ocr+entry`, … */
  number_source?: string | null;
  /** 0..1. */
  number_conf?: number | null;
  plate?: string | null;
  make?: string | null;
  model?: string | null;
  team?: string | null;
  colour?: string | null;
  /** The identify worker reading this car, 0-based. */
  worker?: number;
  /** Visible action effects: airborne, dust, tyre_smoke, spray, flames, sparks, contact, wheel_lift; a motorcycle also knee_down, elbow_down, foot_down. */
  action?: string[];
  /** How the number stands against the entry list: confirmed, not_listed, or null (no list or no number). */
  entry?: 'confirmed' | 'not_listed' | null;
  failures?: string[];
  /** How long this car took, in milliseconds. */
  ms?: number | null;
  /** Epoch seconds. */
  at?: number | null;
};

/** The payload of the `identify-progress` event, a few times a second while identification runs. */
/** The work after the cars, as the identify snapshot reports it (judging frames, then comparing bursts). */
export type IdentifyPhase = {
  name: 'ocr' | 'moments' | 'peaks' | string;
  done: number;
  total: number;
  /** `done` only when that work really ended: the DECIDER node's tick waits for it. */
  state: 'running' | 'done' | 'stopped';
};

export type IdentifyLive = {
  job_id: number;
  state: 'running' | 'done' | 'stopped' | 'error';
  done: number;
  total: number;
  /** Epoch seconds. */
  started_at?: number | null;
  elapsed_ms?: number | null;
  stage: IdentifyStage;
  /** The work after the cars: judging moments, then comparing bursts. Null before it starts. */
  phase?: IdentifyPhase | null;
  /** The vision model this run calls, for the VISION node; null when vision is off (see `vision_off_reason`). */
  model?: string | null;
  /** Why vision is off for this run: turned off for the album, off in Settings, no service switched on, or a shoot type with nothing to ask. Null when it is on. */
  vision_off_reason?: 'album' | 'settings' | 'no_service' | 'lanes' | null;
  /** A plain reason the run is slower than one model alone; `shared_card` means the moments and naming models take turns. */
  note?: 'shared_card' | null;
  /** The first identify stage a Continue would do real work in, captured when the run stopped. */
  resume_stage?: string | null;
  /** The largest run-level phase count seen this run, added by the progress cache so the finished summary can name its work. */
  phaseSeen?: number;
  /** The furthest that phase got before it was replaced or stopped. */
  phaseDone?: number;
  /** Per-stage progress samples for the denoised ETA, added by the progress cache. */
  etaHistory?: { now: number; done: number; total: number; stage: string }[];
  /** The stage and total the ETA samples belong to; a change starts a fresh window. */
  etaStage?: string;
  etaTotal?: number;
  /** How many identify workers run at once: one panel per worker. */
  workers?: number;
  /** The decision model's live feed while it judges frames beside the vision workers. */
  decider?: DeciderLive | null;
  /** Null before the first car is read. */
  current: IdentifyItem | null;
  /** Every car a worker is inside right now, one per identify worker, newest first. */
  active: IdentifyItem[];
  /** Finished cars only, newest first, up to 16. */
  recent: IdentifyItem[];
  errors: string[];
};

/** One detection the identify pass has read: the light row behind the identifications list. */
export type IdentifiedRow = {
  id: number;
  image_id: number;
  cls: string;
  region_type: string | null;
  crop_path: string | null;
  number: string | null;
  plate: string | null;
  number_conf: number | null;
  plate_conf: number | null;
  /** A JSON string: make, model, team, driver, sponsors, confidences. */
  attributes: string | null;
  quality: number | null;
  reviewed: number;
  rejected: number;
  frame_path: string;
  frame_thumb: string | null;
};
export type Identified = { rows: IdentifiedRow[]; total: number; unreviewed: number; shown: number };

/** What `regroup` (and an `update_job_settings` gap/preset patch) returns. */
export type RegroupCounts = { bursts: number; moments: number; keepers: number };

/** One pool's worker count and its cap; `live: false` means "applies next scan". */
export type WorkerLimit = { current: number; min: number; max: number; default: number; live: boolean; hint?: string };

/** The `worker_limits` command: per-stage worker counts and their caps. */
export type WorkerLimits = {
  cores: number;
  cull: WorkerLimit;
  detect: WorkerLimit;
  preview: WorkerLimit;
  identify: WorkerLimit;
  note: string;
};

export type OllamaModel = {
  name: string;
  size: number;
  vision: boolean;
  parameter_size?: string;
  modified_at?: string;
};

export type OllamaModelsResponse = {
  ok: boolean;
  host: string;
  online: boolean;
  models: OllamaModel[];
  error?: string;
};

export type VlmProvider = 'ollama' | 'openrouter' | 'openai' | 'anthropic' | 'gemini' | 'opencode' | 'opencode-go';
/** `provider_models`: the models a provider key can call. */
export type ProviderModelsResponse = { models: { id: string; name: string }[]; error?: string };
/** `decision_models`: only decision-capable, photo-capable models a service offers. */
export type DecisionModel = { id: string; name: string; image: boolean | null; unverified: boolean };
export type DecisionModelsResponse = {
  models: DecisionModel[];
  freeText: boolean;
  note?: string | null;
  error?: string;
};
/** `openrouter_check`: who an OpenRouter key belongs to, without a model call. */
export type OpenRouterCheck = { ok: boolean; label?: string; limit?: number | null; usage?: number | null; error?: string };
/** `openCodeCheck`: the OpenCode model list a key can call, without a model call. */
export type OpenCodeCheck = { ok: boolean; label?: string; error?: string };
export type VlmService = {
  id: string;
  provider: VlmProvider;
  model: string;
  host?: string;
  api_key?: string;
  key_kind?: string;
  enabled: boolean;
};
export type VlmStrategy = 'least_busy' | 'round_robin' | 'random';

/* ── Lightroom bridge (docs/plans/lightroom-bridge.md) ── */

/** `lightroom_export`: the package the Conrod Bridge plugin will pick up from `bridge\out`. */
export type LightroomExport = {
  /** The package's file name without `.json`, shown in the export sheet's result line. */
  package: string;
  /** Frames carried by the package. */
  photos: number;
  /** Absolute path of the written package. */
  path: string;
};

/** `lightroom_import`: counts of matched, unmatched, and missing frames from the import. */
export type LightroomImport = {
  matched: number;
  unmatched: number;
  /** Album frames that have no entry in the catalog (or in the package). */
  missing: number;
  /** Share of keepers that carry `pick = 1`, 0..100; null when nothing could be compared. */
  percent: number | null;
};

/** One package waiting in the bridge; `lightroom_pending` may report it with older field names. */
export type LightroomPackage = {
  name: string;
  album?: string | null;
  photos?: number | null;
  /** Seconds since the package was written. */
  age_s?: number | null;
};

/** `lightroom_pending` returns the rows directly or wrapped; the UI accepts both. */
export type LightroomPending = LightroomPackage[] | { packages: LightroomPackage[] };

/** `lightroom_plugin_status`: the Conrod Bridge plug-in in Lightroom's Modules folder. */
export type LightroomPluginStatus = {
  installed: boolean;
  /** The version marker inside our folder; null when nothing is installed. */
  version: string | null;
  /** Whether this build carries a copy to install. */
  bundled: boolean;
  bundledVersion: string;
  /** A newer bundled copy is waiting for a copy into Lightroom's folder. */
  needsUpdate: boolean;
  modules: string;
  path: string;
  /** Lightroom Classic is open, so it loads the plug-in only at its next start. */
  running: boolean;
  enabled: boolean;
};

/** `install_lightroom_plugin` / `remove_lightroom_plugin`. */
export type LightroomPluginAction = {
  installed: boolean;
  /** True when the bundled copy replaced what was there. */
  updated?: boolean;
  version?: string;
  /** `remove` only: our folder existed and was deleted. */
  removed?: boolean;
  path: string;
  running?: boolean;
};

/** `shoot_stats`' optional catalog column: how many keepers agree with Lightroom's picks. */
export type CatalogMatch = {
  matched: number;
  compared: number;
  /** 0..100; null when nothing could be compared. */
  percent: number | null;
};

