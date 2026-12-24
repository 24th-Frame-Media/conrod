// SPDX-License-Identifier: GPL-3.0-or-later

//! What the two statistics sheets share: the numbers of an album or a library
//! as `ui/panel/stats-parts.slint` lays them out.

use conrod_view::shot_stats::{lists, sharpness, sharpness_note, StatsTile};
use conrod_view::types::ShootStats;
use slint::{ModelRc, VecModel};

use crate::{
    StatsListView, StatsPairView, StatsRowView, StatsShareView, StatsTileView, StatsView,
};

fn model<T: Clone + 'static>(items: impl IntoIterator<Item = T>) -> ModelRc<T> {
    ModelRc::new(items.into_iter().collect::<VecModel<T>>())
}

/// A sheet that knows what it is about and nothing more yet.
pub(super) fn about(lede: &str) -> StatsView {
    StatsView {
        lede: lede.into(),
        ..StatsView::default()
    }
}

pub(super) fn view(
    lede: &str,
    note: &str,
    tiles: Vec<StatsTile>,
    stats: &ShootStats,
) -> StatsView {
    let lists: Vec<StatsListView> = lists(stats)
        .into_iter()
        .map(|list| StatsListView {
            title: list.title.into(),
            note: list.note.into(),
            rows: model(list.rows.into_iter().map(|row| StatsRowView {
                label: row.label.into(),
                count: row.count.into(),
                bar: row.bar as f32,
            })),
        })
        .collect();
    StatsView {
        note: note.into(),
        tiles: model(tiles.into_iter().map(|tile| StatsTileView {
            label: tile.label.into(),
            value: tile.value.into(),
            sub: tile.sub.unwrap_or_default().into(),
        })),
        sharpness: model(sharpness(stats).into_iter().map(|part| StatsShareView {
            label: part.label.into(),
            tone: part.tone.into(),
            count: part.count.into(),
            percent: part.percent as i32,
        })),
        sharpness_note: sharpness_note(stats).into(),
        pairs: model(lists.chunks(2).map(|pair| StatsPairView {
            lists: model(pair.to_vec()),
        })),
        ..about(lede)
    }
}
