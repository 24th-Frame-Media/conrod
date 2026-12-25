//! The statistics of the whole library: its figures, which albums the lenses
//! and settings are counted from, and the rest as [`crate::shot_stats`] shows it.

use crate::i18n::{fmt_number, t};
use crate::shot_stats::{
    hidden_copies, measured, of_photos, share_percent, shooting_time, tile, StatsTile,
};
use crate::types::{GlobalStats, ShootStats};

fn number(value: i64) -> String {
    fmt_number(value as f64)
}

/// The library as one big shoot, for the lists and the sharpness bar.
pub fn as_shoot(stats: &GlobalStats) -> ShootStats {
    ShootStats {
        frames: stats.frames,
        cameras: stats.cameras.clone(),
        lenses: stats.lenses.clone(),
        f_numbers: stats.f_numbers.clone(),
        shutters: stats.shutters.clone(),
        isos: stats.isos.clone(),
        focal_lengths: stats.focal_lengths.clone(),
        pans: stats.pans,
        blurred: stats.blurred,
        soft: stats.soft,
        sharp: stats.sharp,
        af: stats.af.clone(),
        ..ShootStats::default()
    }
}

/// "7 albums".
pub fn albums(count: i64) -> String {
    match count {
        1 => t("1 album", None, None),
        _ => t("{count} albums", Some(&[("count", number(count))]), None),
    }
}

/// The library's figures: photos, time shooting, hit rate and keepers.
pub fn global_tiles(stats: &GlobalStats) -> Vec<StatsTile> {
    let photos = stats.frames.unwrap_or(0);
    if photos <= 0 {
        return Vec::new();
    }
    let mut tiles = vec![tile(
        "photos",
        "Photos",
        number(photos),
        hidden_copies(stats.copies_hidden),
    )];
    if let Some(time) = shooting_time(stats.shooting_seconds) {
        let one = shooting_time(stats.average_shoot_seconds)
            .filter(|_| stats.timed_albums.unwrap_or(0) > 1);
        let one = one.map(|time| t("{time} per album", Some(&[("time", time)]), None));
        tiles.push(tile("time", "Time shooting", time, one));
    }
    let subjects = measured(&as_shoot(stats));
    if let Some(rate) = share_percent(stats.sharp.unwrap_or(0), subjects) {
        let of = Some(t("of subjects are sharp", None, None));
        tiles.push(tile("hit-rate", "Hit rate", format!("{rate}%"), of));
    }
    if let Some(keepers) = stats.keepers {
        tiles.push(tile(
            "keepers",
            "Keepers",
            number(keepers),
            of_photos(keepers, photos),
        ));
    }
    tiles
}

/// Which albums the lenses and settings are counted from, when it is not all.
pub fn complete_note(stats: &GlobalStats) -> String {
    let albums = stats.albums.unwrap_or(0);
    match stats.complete_albums {
        Some(0) if albums > 0 => t(
            "Lenses and settings are not counted yet: no album has them for every photo.",
            None,
            None,
        ),
        Some(complete) if complete < albums => t(
            "Lenses and settings are counted from the {complete} of {albums} albums that have them for every photo.",
            Some(&[("complete", number(complete)), ("albums", number(albums))]),
            None,
        ),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::__reset_for_tests;

    fn stats() -> GlobalStats {
        GlobalStats {
            albums: Some(3),
            complete_albums: Some(2),
            frames: Some(23456),
            copies_hidden: Some(120),
            blurred: Some(100),
            soft: Some(500),
            sharp: Some(400),
            keepers: Some(3500),
            rejected: Some(12),
            shooting_seconds: Some(72_000.0),
            average_shoot_seconds: Some(24_000.0),
            timed_albums: Some(3),
            ..GlobalStats::default()
        }
    }

    #[test]
    fn the_library_has_its_figures_with_a_line_on_each() {
        __reset_for_tests();
        let tiles = global_tiles(&stats());
        let row: Vec<(&str, &str, &str)> = tiles
            .iter()
            .map(|tile| {
                (
                    tile.label.as_str(),
                    tile.value.as_str(),
                    tile.sub.as_deref().unwrap_or(""),
                )
            })
            .collect();
        assert_eq!(
            row,
            [
                ("Photos", "23,456", "120 hidden copies"),
                ("Time shooting", "20 h", "6 h 40 min per album"),
                ("Hit rate", "40%", "of subjects are sharp"),
                ("Keepers", "3,500", "15% of photos"),
            ]
        );
        assert!(global_tiles(&GlobalStats::default()).is_empty());
    }

    #[test]
    fn one_album_is_its_own_average() {
        __reset_for_tests();
        let one = GlobalStats {
            timed_albums: Some(1),
            ..stats()
        };
        assert_eq!(global_tiles(&one)[1].sub, None);
    }

    #[test]
    fn a_library_without_measured_subjects_or_times_leaves_those_out() {
        __reset_for_tests();
        let bare = GlobalStats {
            frames: Some(5),
            ..GlobalStats::default()
        };
        let tiles = global_tiles(&bare);
        assert_eq!(tiles.len(), 1);
        assert_eq!(tiles[0].value, "5");
    }

    #[test]
    fn the_note_says_which_albums_count() {
        __reset_for_tests();
        assert_eq!(
            complete_note(&stats()),
            "Lenses and settings are counted from the 2 of 3 albums that have them for every photo."
        );
        assert_eq!(
            complete_note(&GlobalStats {
                complete_albums: Some(3),
                ..stats()
            }),
            ""
        );
        assert!(complete_note(&GlobalStats {
            complete_albums: Some(0),
            ..stats()
        })
        .starts_with("Lenses and settings are not counted yet"));
        assert_eq!(complete_note(&GlobalStats::default()), "");
    }

    #[test]
    fn albums_are_counted_in_words() {
        __reset_for_tests();
        assert_eq!(albums(1), "1 album");
        assert_eq!(albums(1200), "1,200 albums");
    }
}
