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
