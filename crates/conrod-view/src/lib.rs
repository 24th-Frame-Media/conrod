//! Conrod's view logic, with no Slint in it.
//!
//! The port keeps the UI's decisions in plain Rust: layout math, formatting,
//! selection and the typed payloads the engine hands the window. The Slint
//! tree only draws what these types say.
//!
//! The typed review payload lives in the engine (it is mapped straight from
//! the database there) and is re-exported here so the UI has one import path
//! for everything it reads.

pub mod contrast;

pub use conrod_engine::review_types;

pub mod album;
pub mod apply;
pub mod composition;
pub mod decisions;
pub mod entry_check;
pub mod export;
pub mod facets;
pub mod format;
pub mod global_stats;
pub mod hotkey_scope;
pub mod i18n;
pub mod identified;
pub mod library;
pub mod moments;
pub mod navigation;
pub mod review;
pub mod shot;
pub mod shot_stats;
pub mod snapshot_order;
pub mod stacks;
pub mod subjects;
pub mod taste;
pub mod types;
pub mod undo;
pub mod viewer;
pub mod zoom;
