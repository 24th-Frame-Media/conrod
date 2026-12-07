//! The library-wide statistics dialog's view model: hero tiles, the
//! completeness note and the gear shape the shoot dialog's row builders read.
//!
//! Port of `frontend/src/lib/globalStats.mjs`. Pure, so the reading decisions
//! (hit rate, keeper rate, which albums carry gear data) are testable without a
//! window.

use crate::i18n::{fmt_number, t, tx};
use crate::shot::format_duration;
use crate::shot_stats::{camera_rows, lens_rows, share_percent, GearRow, GearRows};
use crate::types::{GlobalStats, MostUsed, ShootStats};

fn count(value: Option<i64>) -> Option<String> {
    value.map(|value| fmt_number(value as f64))
}

fn albums_label(n: i64) -> String {
    format!(
        "{} {}",
        fmt_number(n as f64),
        if n == 1 { "album" } else { "albums" }
    )
}

/// Subjects that got a sharpness verdict: sharp + soft + blurred across every album.
pub fn measured_subjects(stats: Option<&GlobalStats>) -> i64 {
    let Some(stats) = stats else {
        return 0;
    };
    [stats.sharp, stats.soft, stats.blurred]
        .into_iter()
        .flatten()
        .map(|part| part.max(0))
        .sum()
}

/// The sharp subject rate as a whole percent; `None` when no subject was measured.
pub fn sharp_rate(stats: Option<&GlobalStats>) -> Option<i64> {
    let stats = stats?;
    share_percent(
        stats.sharp.map(|sharp| sharp as f64),
        Some(measured_subjects(Some(stats)) as f64),
    )
}

/// Effective keeper frames as a whole percent of every frame; `None` without frames.
pub fn keeper_rate(stats: Option<&GlobalStats>) -> Option<i64> {
    let stats = stats?;
    share_percent(
        stats.keepers.map(|keepers| keepers as f64),
        stats.frames.map(|frames| frames as f64),
    )
}

/// The four hero tiles: frames, time shooting, hit rate and keepers.
pub fn global_tiles(stats: Option<&GlobalStats>) -> Vec<crate::shot_stats::StatsTile> {
    use crate::shot_stats::StatsTile;
    let Some(stats) = stats else {
        return Vec::new();
    };
    let Some(frames) = stats.frames.filter(|frames| *frames > 0) else {
        return Vec::new();
    };
    let mut tiles = Vec::new();

    let mut frame_sub = Vec::new();
    if let Some(albums) = stats.albums.filter(|albums| *albums > 0) {
        frame_sub.push(albums_label(albums));
    }
    if let Some(hidden) = stats.copies_hidden.filter(|hidden| *hidden > 0) {
        frame_sub.push(format!("{} hidden", fmt_number(hidden as f64)));
    }
    tiles.push(StatsTile {
        key: "frames".to_string(),
        label: tx("Frames").to_string(),
        value: fmt_number(frames as f64),
        sub: (!frame_sub.is_empty()).then(|| frame_sub.join(" · ")),
    });

    let timed = stats.timed_albums;
    // The hero value is one line: the total uses the short minute word so it
    // fits a 163 px tile; the average sub keeps the full one.
    let total = format_duration(stats.shooting_seconds).map(|total| {
        total
            .strip_suffix(" min")
            .map(|rest| format!("{rest} m"))
            .unwrap_or(total)
    });
    if let (Some(_), Some(total)) = (timed.filter(|timed| *timed > 0), total) {
        let average = format_duration(stats.average_shoot_seconds);
        tiles.push(StatsTile {
            key: "time".to_string(),
            label: tx("Time shooting").to_string(),
            value: total,
            sub: average.map(|average| format!("avg {average} per shoot")),
        });
    }

    if let Some(rate) = sharp_rate(Some(stats)) {
        tiles.push(StatsTile {
            key: "hit-rate".to_string(),
            label: tx("Hit rate").to_string(),
            value: format!("{rate}%"),
            sub: Some(format!(
                "{} of {} subjects sharp",
                fmt_number(stats.sharp.unwrap_or(0) as f64),
                fmt_number(measured_subjects(Some(stats)) as f64)
            )),
        });
    }

    if let Some(keepers) = stats.keepers {
        let mut sub = Vec::new();
        if let Some(kept) = keeper_rate(Some(stats)) {
            sub.push(format!("{kept}% of frames kept"));
        }
        if let Some(rejected) = stats.rejected.filter(|rejected| *rejected > 0) {
            sub.push(format!("{} rejected", fmt_number(rejected as f64)));
        }
        tiles.push(StatsTile {
            key: "keepers".to_string(),
            label: tx("Keepers").to_string(),
            value: count(Some(keepers)).unwrap_or_default(),
            sub: (!sub.is_empty()).then(|| sub.join(" · ")),
        });
    }

    tiles
}

/// Why the gear and exposure figures cover fewer albums than the library holds.
pub fn complete_note(stats: Option<&GlobalStats>) -> Option<String> {
    let stats = stats?;
    let complete = stats.complete_albums?;
    let albums = stats.albums?;
    if complete <= 0 || complete >= albums {
        return None;
    }
    Some(t(
        "Gear and exposure from {complete} of {albums} albums with complete shot data.",
        Some(&[
            ("complete", fmt_number(complete as f64)),
            ("albums", fmt_number(albums as f64)),
        ]),
        None,
    ))
}

/// The stats-shaped object `camera_rows`/`lens_rows` read: gear shares are of
/// the complete albums' frames, so an incomplete album cannot shrink every bar.
pub fn global_gear(stats: Option<&GlobalStats>) -> ShootStats {
    let Some(stats) = stats else {
        return ShootStats::default();
    };
    ShootStats {
        frames: Some(stats.complete_frames.unwrap_or(0).max(0)),
        cameras: stats.cameras.clone(),
        lenses: stats.lenses.clone(),
        most_used: MostUsed {
            camera: stats.most_used.camera.clone(),
            lens: stats.most_used.lens.clone(),
            ..MostUsed::default()
        },
        ..ShootStats::default()
    }
}

/// Camera rows for the gear list, biggest first, over the complete albums' frames.
pub fn global_camera_rows(stats: Option<&GlobalStats>) -> Vec<GearRow> {
    camera_rows(Some(&global_gear(stats)))
}

/// Lens rows, top five with the most-used flag, over the complete albums' frames.
pub fn global_lens_rows(stats: Option<&GlobalStats>, limit: usize) -> GearRows {
    lens_rows(Some(&global_gear(stats)), limit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::__reset_for_tests;
    use crate::types::StatName;

    fn stats() -> GlobalStats {
        GlobalStats {
            albums: Some(3),
            complete_albums: Some(2),
            frames: Some(23456),
            complete_frames: Some(15000),
            copies_hidden: Some(120),
            size_bytes: Some(123456789),
            cameras: vec![StatName {
                name: "Canon EOS R7 358".to_string(),
                count: 12000,
            }],
            lenses: vec![
                StatName {
                    name: "RF-S 18-150mm".to_string(),
                    count: 9000,
                },
                StatName {
                    name: "EF100-400mm".to_string(),
                    count: 3000,
                },
                StatName {
                    name: "RF24-70mm".to_string(),
                    count: 2000,
                },
                StatName {
                    name: "50mm".to_string(),
                    count: 700,
                },
                StatName {
                    name: "85mm".to_string(),
                    count: 200,
                },
                StatName {
                    name: "24mm".to_string(),
                    count: 100,
                },
            ],
            most_used: MostUsed {
                camera: Some("Canon EOS R7 358".to_string()),
                lens: Some("RF-S 18-150mm".to_string()),
                f_number: Some(6.3),
                shutter: Some(0.008),
                iso: Some(100.0),
                focal_length: Some(50.0),
            },
            f_numbers: vec![crate::types::StatValue {
                value: Some(6.3),
                count: 1149,
            }],
            shutters: vec![crate::types::StatValue {
                value: Some(0.008),
                count: 1223,
            }],
            isos: vec![crate::types::StatValue {
                value: Some(100.0),
                count: 3327,
            }],
            focal_lengths: vec![crate::types::StatValue {
                value: Some(50.0),
                count: 2000,
            }],
            pans: Some(2673),
            bursts: Some(824),
            blurred: Some(246),
            soft: Some(5204),
            sharp: Some(3284),
            af: Some(crate::types::AfCounts {
                frames: 23456,
                missing: 0,
                off_subject: 291,
                no_subject: 80,
                soft: 48,
            }),
            keepers: Some(1022),
            rejected: Some(3),
            shooting_seconds: Some(72000.0),
            average_shoot_seconds: Some(7200.0),
            longest_shoot_seconds: Some(9000.0),
            timed_albums: Some(10),
        }
    }

    #[test]
    fn an_empty_library_has_no_rates_no_tiles_and_no_note() {
        __reset_for_tests();
        assert_eq!(measured_subjects(Some(&GlobalStats::default())), 0);
        assert_eq!(measured_subjects(None), 0);
        assert_eq!(sharp_rate(Some(&GlobalStats::default())), None);
        assert_eq!(
            sharp_rate(Some(&GlobalStats {
                sharp: Some(0),
                soft: Some(0),
                blurred: Some(0),
                ..GlobalStats::default()
            })),
            None
        );
        assert_eq!(keeper_rate(Some(&GlobalStats::default())), None);
        assert_eq!(
            keeper_rate(Some(&GlobalStats {
                frames: Some(0),
                keepers: Some(0),
                ..GlobalStats::default()
            })),
            None
        );
        assert!(global_tiles(Some(&GlobalStats::default())).is_empty());
        assert!(global_tiles(Some(&GlobalStats {
            frames: Some(0),
            keepers: Some(0),
            ..GlobalStats::default()
        }))
        .is_empty());
        assert!(global_tiles(None).is_empty());
        assert_eq!(complete_note(Some(&GlobalStats::default())), None);
        assert!(global_camera_rows(Some(&GlobalStats::default())).is_empty());
        assert_eq!(
            global_lens_rows(Some(&GlobalStats::default()), 5),
            GearRows::default()
        );
    }

    #[test]
    fn the_hit_rate_is_the_sharp_share_of_the_subjects_that_got_a_verdict() {
        __reset_for_tests();
        let stats = stats();
        assert_eq!(measured_subjects(Some(&stats)), 8734);
        assert_eq!(sharp_rate(Some(&stats)), Some(38));
        assert_eq!(
            sharp_rate(Some(&GlobalStats {
                sharp: Some(2),
                soft: Some(1),
                blurred: Some(0),
                ..GlobalStats::default()
            })),
            Some(67)
        );
        assert_eq!(
            sharp_rate(Some(&GlobalStats {
                sharp: Some(1),
                soft: Some(2),
                blurred: Some(0),
                ..GlobalStats::default()
            })),
            Some(33)
        );
        assert_eq!(
            sharp_rate(Some(&GlobalStats {
                sharp: Some(100),
                soft: Some(0),
                blurred: Some(0),
                ..GlobalStats::default()
            })),
            Some(100)
        );
        // Keepers are not the hit rate: the sharp subject rate stands on verdicts alone.
        assert_eq!(
            sharp_rate(Some(&GlobalStats {
                sharp: Some(1),
                soft: Some(3),
                blurred: Some(0),
                keepers: Some(99),
                frames: Some(100),
                ..GlobalStats::default()
            })),
            Some(25)
        );
    }

    #[test]
    fn the_keeper_rate_is_effective_keepers_over_every_frame() {
        __reset_for_tests();
        assert_eq!(keeper_rate(Some(&stats())), Some(4));
        assert_eq!(
            keeper_rate(Some(&GlobalStats {
                frames: Some(3),
                keepers: Some(1),
                ..GlobalStats::default()
            })),
            Some(33)
        );
        assert_eq!(
            keeper_rate(Some(&GlobalStats {
                frames: Some(10),
                keepers: Some(0),
                ..GlobalStats::default()
            })),
            Some(0)
        );
        assert_eq!(
            keeper_rate(Some(&GlobalStats {
                frames: Some(0),
                keepers: Some(5),
                ..GlobalStats::default()
            })),
            None
        );
    }

    #[test]
    fn the_hero_tiles_read_frames_time_hit_rate_and_keepers_in_that_order() {
        __reset_for_tests();
        let stats = stats();
        let tiles = global_tiles(Some(&stats));
        assert_eq!(
            tiles
                .iter()
                .map(|tile| tile.key.as_str())
                .collect::<Vec<_>>(),
            ["frames", "time", "hit-rate", "keepers"]
        );
        assert_eq!(
            tiles
                .iter()
                .map(|tile| tile.label.as_str())
                .collect::<Vec<_>>(),
            ["Frames", "Time shooting", "Hit rate", "Keepers"]
        );
        assert_eq!(tiles[0].value, "23,456");
        assert_eq!(tiles[0].sub.as_deref(), Some("3 albums · 120 hidden"));
        assert_eq!(tiles[1].value, "20 h");
        assert_eq!(tiles[1].sub.as_deref(), Some("avg 2 h per shoot"));
        assert_eq!(
            global_tiles(Some(&GlobalStats {
                shooting_seconds: Some(41136.0),
                average_shoot_seconds: Some(20568.0),
                ..stats.clone()
            }))[1]
                .value,
            "11 h 26 m"
        );
        assert_eq!(tiles[2].value, "38%");
        assert_eq!(
            tiles[2].sub.as_deref(),
            Some("3,284 of 8,734 subjects sharp")
        );
        assert_eq!(tiles[3].value, "1,022");
        assert_eq!(
            tiles[3].sub.as_deref(),
            Some("4% of frames kept · 3 rejected")
        );
    }

    #[test]
    fn a_library_with_no_timed_album_drops_the_time_tile() {
        __reset_for_tests();
        let stats = stats();
        let keys = ["frames", "hit-rate", "keepers"];
        assert_eq!(
            global_tiles(Some(&GlobalStats {
                timed_albums: Some(0),
                ..stats.clone()
            }))
            .iter()
            .map(|tile| tile.key.as_str())
            .collect::<Vec<_>>(),
            keys
        );
        assert_eq!(
            global_tiles(Some(&GlobalStats {
                shooting_seconds: Some(0.0),
                ..stats.clone()
            }))
            .iter()
            .map(|tile| tile.key.as_str())
            .collect::<Vec<_>>(),
            keys
        );
        assert_eq!(
            global_tiles(Some(&GlobalStats {
                timed_albums: None,
                ..stats
            }))
            .iter()
            .map(|tile| tile.key.as_str())
            .collect::<Vec<_>>(),
            keys
        );
    }

    #[test]
    fn the_frames_tile_counts_albums_and_only_mentions_hidden_copies_when_there_are_some() {
        __reset_for_tests();
        let stats = stats();
        assert_eq!(
            global_tiles(Some(&GlobalStats {
                copies_hidden: Some(0),
                ..stats.clone()
            }))[0]
                .sub
                .as_deref(),
            Some("3 albums")
        );
        assert_eq!(
            global_tiles(Some(&GlobalStats {
                albums: Some(1),
                copies_hidden: Some(0),
                ..stats.clone()
            }))[0]
                .sub
                .as_deref(),
            Some("1 album")
        );
        assert_eq!(
            global_tiles(Some(&GlobalStats {
                albums: Some(0),
                copies_hidden: Some(0),
                ..stats.clone()
            }))[0]
                .sub,
            None
        );
        assert_eq!(
            global_tiles(Some(&GlobalStats {
                rejected: Some(0),
                ..stats
            }))[3]
                .sub
                .as_deref(),
            Some("4% of frames kept")
        );
    }

    #[test]
    fn the_completeness_note_names_the_albums_that_carry_gear_and_exposure_data() {
        __reset_for_tests();
        let stats = stats();
        assert_eq!(
            complete_note(Some(&stats)).as_deref(),
            Some("Gear and exposure from 2 of 3 albums with complete shot data.")
        );
        assert_eq!(
            complete_note(Some(&GlobalStats {
                complete_albums: Some(3),
                ..stats.clone()
            })),
            None
        );
        assert_eq!(
            complete_note(Some(&GlobalStats {
                complete_albums: Some(0),
                ..stats.clone()
            })),
            None
        );
        assert_eq!(
            complete_note(Some(&GlobalStats {
                albums: Some(1),
                complete_albums: Some(0),
                ..GlobalStats::default()
            })),
            None
        );
        assert_eq!(
            complete_note(Some(&GlobalStats {
                albums: Some(2),
                ..GlobalStats::default()
            })),
            None
        );
    }

    #[test]
    fn gear_shares_are_of_the_complete_albums_frames_not_the_whole_library() {
        __reset_for_tests();
        let stats = stats();
        let gear = global_gear(Some(&stats));
        assert_eq!(gear.frames, Some(15000));
        assert_eq!(gear.most_used.camera.as_deref(), Some("Canon EOS R7 358"));
        assert_eq!(gear.most_used.lens.as_deref(), Some("RF-S 18-150mm"));
        let cameras = global_camera_rows(Some(&stats));
        assert_eq!(
            cameras
                .iter()
                .map(|row| row.name.as_str())
                .collect::<Vec<_>>(),
            ["Canon EOS R7 358"]
        );
        assert_eq!(cameras[0].share, Some(80));
        let lenses = global_lens_rows(Some(&stats), 5);
        assert_eq!(lenses.rows.len(), 5);
        assert_eq!(lenses.more, 1);
        assert_eq!(
            lenses
                .rows
                .iter()
                .map(|row| row.name.as_str())
                .collect::<Vec<_>>(),
            ["RF-S 18-150mm", "EF100-400mm", "RF24-70mm", "50mm", "85mm"]
        );
        assert_eq!(lenses.rows[0].share, Some(60));
        assert!(lenses.rows[0].most_used);
        assert!(!lenses.rows[1].most_used);
        assert_eq!(
            global_camera_rows(Some(&GlobalStats {
                frames: Some(23456),
                complete_frames: Some(0),
                complete_albums: Some(0),
                ..stats
            }))[0]
                .share,
            None
        );
    }
}
