//! The grid's data: the browser's rows, and the window of cells the sheet
//! instantiates of them.
//!
//! `rows` turns the review payload into one cheap view-model a frame (no
//! pictures), and `cells` is greycard's slot model: a fixed window of rows
//! around the ones on screen, a row always in the slot its number falls on
//! modulo the slots, so a scroll makes cells afresh only where rows left.

pub mod card_meta;
pub mod cells;
pub mod rows;
