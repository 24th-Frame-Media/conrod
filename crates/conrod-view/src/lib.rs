//! Conrod's view logic, with no Slint in it.
//!
//! The port keeps the UI's decisions in plain Rust: layout math, formatting,
//! selection and the typed payloads the engine hands the window. The Slint
//! tree only draws what these types say.
//!
//! The typed review payload lives in the engine (it is mapped straight from
//! the database there) and is re-exported here so the UI has one import path
//! for everything it reads.

pub mod activity_error;
pub mod contrast;

pub use conrod_engine::review_types;

pub mod ai_card;
pub mod album;
pub mod album_tally;
pub mod apply;
pub mod benchmark;
pub mod bulk;
pub mod card;
pub mod category;
pub mod cells;
pub mod columns;
pub mod composition;
pub mod cull_queue;
pub mod decider;
pub mod decisions;
pub mod dev_info;
pub mod engine_text;
pub mod entry_check;
pub mod export;
pub mod facets;
pub mod filmstrip;
pub mod format;
pub mod global_stats;
pub mod grid;
pub mod grid_guard;
pub mod grouping_fields;
pub mod health;
pub mod hotkey_scope;
pub mod i18n;
pub mod identified;
pub mod identify;
pub mod identify_flow;
pub mod import_sheet;
pub mod import_wall;
pub mod ingest;
pub mod job_state;
pub mod inspector;
pub mod known;
pub mod layout;
pub mod library;
pub mod lightroom;
pub mod lightroom_plugin;
pub mod model_size;
pub mod model_updates;
pub mod moments;
pub mod navigation;
pub mod panes;
pub mod pc_card;
pub mod preset_policy;
pub mod progress_cache;
pub mod programs;
pub mod progress_words;
pub mod reject_line;
pub mod rerun;
pub mod review;
pub mod scan;
pub mod scan_error;
pub mod scan_page;
pub mod scan_wall;
pub mod selection;
pub mod settings;
pub mod shoot_save;
pub mod shot;
pub mod shot_stats;
pub mod side_filters;
pub mod snapshot_order;
pub mod stacks;
pub mod stage_state;
pub mod startup;
pub mod strip;
pub mod subjects;
pub mod surface;
pub mod swatch;
pub mod taste;
pub mod theme;
pub mod types;
pub mod undo;
pub mod updates;
pub mod viewer;
pub mod vision;
pub mod vlm;
pub mod whats_new;
pub mod wizard;
pub mod workflow;
pub mod zoom;
