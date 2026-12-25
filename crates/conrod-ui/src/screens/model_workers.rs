//! The "Photos at a time" card (`ui/panel/model-workers.slint`): the words and
//! numbers Settings → AI models and the Identify page both show.

use conrod_view::stage_state::stage_name;
use conrod_view::surface::ConcurrencyView;

use crate::{ModelWorkersCard, ModelWorkersRow};

/// The card for a view of the two models, and its fields.
pub(crate) fn card(view: &ConcurrencyView) -> (ModelWorkersCard, Vec<ModelWorkersRow>) {
    let card = ModelWorkersCard {
        shown: view.visible,
        tight: view.vram.warning.as_str().into(),
        note: view.explanation.as_str().into(),
        room: view.room.as_str().into(),
    };
    let row = |key: &str, step: &str, value: i64| ModelWorkersRow {
        key: key.into(),
        label: stage_name(Some(step)).into(),
        value: value.clamp(1, 16) as i32,
    };
    let rows = if view.visible {
        vec![
            row(
                view.seats.decision_key,
                "identify:decision",
                view.seats.decision,
            ),
            row(view.seats.vision_key, "identify:vision", view.seats.vision),
        ]
    } else {
        Vec::new()
    };
    (card, rows)
}
