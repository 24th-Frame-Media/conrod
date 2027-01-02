//! Conrod's pure logic.
//!
//! Everything here is deterministic and free of IO, so it can be checked
//! against recorded snapshots (see `fixtures` and the `regression` test)
//! rather than against a reading of its source.

pub mod analysis;
pub mod bursts;
pub mod capabilities;
pub mod culling;
pub mod dealer;
pub mod decision;
pub mod entrylist;
pub mod fastpath;
pub mod framing;
pub mod grouping;
pub mod keywords;
pub mod mapping;
pub mod marques;
pub mod model_size;
pub mod model_updates;
pub mod models;
pub mod moments;
pub mod normalise;
pub mod packs;
pub mod profile;
pub mod progress;
pub mod race_number;
pub mod reconcile;
pub mod registry;
pub mod ridge;
pub mod sets;
pub mod settings;
pub mod sport;
pub mod tasks;
pub mod text;
pub mod user_profile;
pub mod vocab_v4;
pub mod workflow;
