//! The window's pages, one module each. L10's splash lives in `app.slint`
//! still; L12's kit gallery and the review grid's controller (`--page
//! grid-demo`) are the pages here, and the screens that follow add their own
//! modules.

pub mod ai_settings;
pub mod benchmark;
pub mod detections_ctl;
pub mod export;
pub mod global_stats;
pub mod greycard_preset;
pub mod grid_ctl;
pub mod identifications;
pub mod import;
mod import_wall;
pub mod inspector;
pub mod kit;
pub mod known;
pub mod library;
pub mod lightroom;
pub mod lightroom_import;
pub mod lightroom_requests;
pub mod loupe_ctl;
mod model_workers;
mod pictures;
mod policy_card;
pub mod programs;
pub mod reject_line;
pub mod review;
pub mod review_sheets;
pub mod review_top;
pub mod scan;
mod scan_rail;
mod scan_wall;
pub mod settings;
pub mod settings_extra;
pub mod shoot_settings;
pub mod shoot_stats;
pub mod stacks_ctl;
mod stats_parts;
pub mod wizard;
