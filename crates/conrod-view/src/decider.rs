//! Pure logic for the decision model's two surfaces: the DECIDER node of the
//! ingest flowchart (and its lane) and the Settings card. The engine fills
//! `DeciderLive` / `DeciderStatus`; see `crates/conrod-engine/src/decider.rs`.
//!
//! Port of `frontend/src/lib/decider.mjs`.

use crate::i18n::t;
use crate::types::{DeciderLive, DeciderStatus, IdentifyPhase};

/// States in which the model cannot run on this machine as things stand: the
/// node is drawn dimmed.
const UNAVAILABLE: [&str; 5] = ["off", "not_installed", "installing", "no_gpu", "no_vram"];

/// The short word for a state, as the node's subline.
pub fn decider_word(state: &str) -> String {
    let word = match state {
        "off" => "off",
        "not_installed" => "not downloaded",
        "installing" => "installing",
        "no_gpu" => "no GPU",
        "no_vram" => "low VRAM",
        "ready" => "ready",
        "loading" => "loading",
        "running" => "deciding",
        "error" => "error",
        _ => "off",
    };
    t(word, None, None)
}

/// A flowchart node in the shape the DECIDER surfaces draw.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeciderNode {
    pub id: &'static str,
    pub number: String,
    pub label: String,
    pub sub: String,
    pub meta: String,
    pub title: String,
    pub state: &'static str,
    pub off: bool,
    pub filter: Option<&'static str>,
}

/// Does the decision model have anything to show in the workers grid: it is
/// awake, or it answered something.
pub fn decider_active(live: Option<&DeciderLive>) -> bool {
    let Some(live) = live else { return false };
    live.state == "running"
        || live.state == "loading"
        || live.busy > 0
        || !live.recent.is_empty()
        || live.current.is_some()
}

/// A decision model feed with nothing in flight: a finished run never shows
/// "1 live".
pub fn settle_decider(live: Option<&DeciderLive>) -> Option<DeciderLive> {
    let Some(live) = live else { return None };
    let awake = live.state == "running" || live.state == "loading";
    Some(DeciderLive {
        busy: 0,
        queued: 0,
        current: None,
        state: if awake {
            "ready".to_string()
        } else {
            live.state.clone()
        },
        ..live.clone()
    })
}

/// The decision model's feed for ONE album. `decider-progress` is a single
/// global slot with no job id, so it can only describe the run that is
/// happening now:
///  - the identify snapshot of this album carries its own copy, which always
///    wins;
///  - a global event belongs to this album only when the event names it, or
///    (older engines send no job id) when this album is the one running (its
///    scan is the active job, or its identify operation is in flight). Album B
///    never shows album A's lane;
///  - once this album's run has ended nothing in the feed is live any more.
pub fn decider_for_job(
    per_job: Option<&DeciderLive>,
    global: Option<&DeciderLive>,
    job_id: Option<i64>,
    active_job: Option<i64>,
    identifying: bool,
    ended: bool,
) -> Option<DeciderLive> {
    let mut live: Option<DeciderLive> = None;
    if let Some(per_job) = per_job {
        live = Some(per_job.clone());
    } else if let Some(global) = global {
        match global.job_id {
            Some(named) => {
                if Some(named) == job_id {
                    live = Some(global.clone());
                }
            }
            None => {
                if job_id.is_some() && (identifying || active_job == job_id) {
                    live = Some(global.clone());
                }
            }
        }
    }
    if ended {
        settle_decider(live.as_ref())
    } else {
        live
    }
}

/// `420 ms` under a second, `1.3 s` above; `""` for nothing.
pub fn ms_words(ms: Option<f64>) -> String {
    let Some(ms) = ms.filter(|ms| ms.is_finite()) else {
        return String::new();
    };
    if ms < 1000.0 {
        format!("{} ms", ms.round() as i64)
    } else {
        format!("{:.1} s", ms / 1000.0)
    }
}

/// The DECIDER node of the flowchart, in the shape of the other nodes.
///
/// `serving` is the cloud decision service actually doing the moments job; when
/// set, the node names it instead of the local model's install state.
///
/// `phase` is the identify run's run-level phase: the tick waits for it to
/// finish, so a lane that is between frames — or still comparing bursts — never
/// checks off early.
pub fn decider_node(
    live: Option<&DeciderLive>,
    serving: Option<&str>,
    phase: Option<&IdentifyPhase>,
) -> DeciderNode {
    let cloud = serving.filter(|serving| !serving.is_empty()).is_some();
    let state = live.map(|live| live.state.as_str()).unwrap_or("off");
    let busy =
        live.map(|live| live.busy > 0).unwrap_or(false) || state == "loading" || state == "running";
    let answered = live.map(|live| live.done).unwrap_or(0);
    let off = !cloud && UNAVAILABLE.contains(&state) && !busy && answered == 0;
    // The box says what the model is for; the file and speed live in the meta
    // line and the tooltip.
    let sub = if cloud {
        serving.unwrap_or("").to_string()
    } else if off {
        format!("Moments · {}", decider_word(state))
    } else {
        "Moments".to_string()
    };
    let frames = if answered > 0 || busy {
        format!("{} frames", crate::i18n::fmt_number(answered as f64))
    } else {
        String::new()
    };
    let errors = live.map(|live| live.errors).unwrap_or(0);
    let failed = if errors > 0 {
        format!("{} failed", crate::i18n::fmt_number(errors as f64))
    } else {
        String::new()
    };
    let avg = live.and_then(|live| live.avg_ms).filter(|ms| *ms > 0.0);
    let meta = if off {
        String::new()
    } else {
        [
            frames,
            failed,
            avg.map(|ms| ms_words(Some(ms))).unwrap_or_default(),
        ]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
    };
    let title = if cloud {
        serving.unwrap_or("").to_string()
    } else {
        [
            sub.clone(),
            live.map(|live| live.message.clone()).unwrap_or_default(),
            live.and_then(|live| live.device.clone())
                .unwrap_or_default(),
            live.and_then(|live| live.model.clone()).unwrap_or_default(),
        ]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
    };
    let run = phase.filter(|phase| phase.name == "moments" || phase.name == "peaks");
    // A phase the run never finished (stopped, or failed) must not pulse
    // forever: the node stays pending until the run is continued.
    let tick = match run {
        Some(run) if run.state == "done" => "done",
        Some(run) if run.state == "stopped" => "pending",
        Some(_) => "active",
        None if busy => "active",
        None if answered > 0 => "done",
        None => "pending",
    };
    DeciderNode {
        id: "decider",
        number: String::new(),
        label: t("Decider", None, None),
        sub,
        meta,
        title,
        state: tick,
        off,
        filter: Some("decider"),
    }
}

/// A probability as `87%`; under 1% as `<1%`.
pub fn percent(p: f64) -> String {
    let v = if p.is_finite() {
        p.clamp(0.0, 1.0)
    } else {
        0.0
    } * 100.0;
    if v > 0.0 && v < 1.0 {
        "<1%".to_string()
    } else {
        format!("{}%", v.round() as i64)
    }
}

/// The tone of an answer's bar: a confident one is good, a coin toss is
/// neutral.
pub fn bar_tone(p: f64) -> &'static str {
    if p >= 0.8 {
        "good"
    } else if p >= 0.6 {
        "warn"
    } else {
        "none"
    }
}

/// Bytes as `5.9 GB` / `640 MB`.
pub fn size_words(bytes: f64) -> String {
    let b = if bytes.is_finite() { bytes } else { 0.0 };
    if b >= 1e9 {
        format!("{:.1} GB", b / 1e9)
    } else {
        format!("{} MB", (b / 1e6).round() as i64)
    }
}

/// The settings card's headline: tone, title and detail for a status.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatusLine {
    pub tone: &'static str,
    pub title: String,
    pub detail: String,
}

pub fn status_line(status: Option<&DeciderStatus>) -> StatusLine {
    let Some(status) = status else {
        return StatusLine {
            tone: "idle",
            title: t("Checking…", None, None),
            detail: String::new(),
        };
    };
    let gpu = status
        .gpu
        .as_ref()
        .map(|gpu| gpu.name.clone())
        .unwrap_or_default();
    match status.state.as_str() {
        "no_gpu" => StatusLine {
            tone: "bad",
            title: t("Not on this PC", None, None),
            detail: status.message.clone(),
        },
        "no_vram" => StatusLine {
            tone: "bad",
            title: t("Not enough graphics memory", None, None),
            detail: status.message.clone(),
        },
        "error" => StatusLine {
            tone: "bad",
            title: t("Failed", None, None),
            detail: status.message.clone(),
        },
        "installing" => {
            let pct = match &status.install {
                Some(install) if install.total > 0 => {
                    (install.done as f64 / install.total as f64 * 100.0).round() as i64
                }
                _ => 0,
            };
            let detail = match &status.install {
                Some(install) => t(
                    "{done} of {total}",
                    Some(&[
                        ("done", size_words(install.done as f64)),
                        ("total", size_words(install.total as f64)),
                    ]),
                    None,
                ),
                None => String::new(),
            };
            StatusLine {
                tone: "warn",
                title: t(
                    "Installing… {percent}%",
                    Some(&[("percent", pct.to_string())]),
                    None,
                ),
                detail,
            }
        }
        "not_installed" => StatusLine {
            tone: "idle",
            title: t("Not downloaded", None, None),
            detail: t(
                "{size} to download",
                Some(&[("size", size_words(status.download_bytes as f64))]),
                None,
            ),
        },
        "off" => StatusLine {
            tone: "idle",
            title: t("Off", None, None),
            detail: if status.installed {
                t("Installed. Turn it on below.", None, None)
            } else {
                t("Download it, then turn it on.", None, None)
            },
        },
        _ => StatusLine {
            tone: "ok",
            title: if status.state == "running" {
                t("Running", None, None)
            } else {
                t("Ready", None, None)
            },
            detail: gpu,
        },
    }
}

/// Can the Install button be offered: something is missing, nothing is
/// installing, and the GPU can hold it.
pub fn can_install(status: Option<&DeciderStatus>) -> bool {
    let Some(status) = status else { return false };
    if status.state == "no_gpu" || status.state == "no_vram" || status.state == "installing" {
        return false;
    }
    status.needs_install
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{DeciderResult, DeciderSaid, IdentifyLive};

    fn live() -> DeciderLive {
        DeciderLive {
            state: "ready".into(),
            enabled: true,
            message: "Ready.".into(),
            model: Some("Conrod Decider".into()),
            device: Some("RTX 3070 Ti".into()),
            capacity: 1,
            busy: 0,
            queued: 0,
            done: 0,
            errors: 0,
            avg_ms: None,
            current: None,
            recent: Vec::new(),
            install: None,
            job_id: None,
        }
    }

    #[test]
    fn the_node_says_why_it_is_dimmed_and_counts_frames_once_it_works() {
        for (state, word) in [
            ("off", "off"),
            ("not_installed", "not downloaded"),
            ("no_vram", "low VRAM"),
            ("no_gpu", "no GPU"),
        ] {
            let node = decider_node(
                Some(&DeciderLive {
                    state: state.into(),
                    ..live()
                }),
                None,
                None,
            );
            assert!(node.off, "{state}");
            assert_eq!(node.sub, format!("Moments · {word}"));
            assert_eq!(node.state, "pending");
            assert_eq!(node.meta, "", "no counters on an off node");
        }
        let idle = decider_node(Some(&live()), None, None);
        assert_eq!(
            (idle.off, idle.state, idle.sub.as_str()),
            (false, "pending", "Moments")
        );
        let busy = decider_node(
            Some(&DeciderLive {
                state: "running".into(),
                busy: 1,
                done: 12,
                errors: 1,
                avg_ms: Some(340.0),
                ..live()
            }),
            None,
            None,
        );
        assert_eq!(
            (busy.off, busy.state, busy.sub.as_str()),
            (false, "active", "Moments")
        );
        assert!(busy.meta.contains("12 frames"));
        assert!(busy.meta.contains("1 failed"));
        assert!(!busy.meta.contains("int8") && !busy.meta.contains("int4"));
        assert!(busy.meta.contains("340 ms"));
        let finished = decider_node(
            Some(&DeciderLive {
                done: 40,
                avg_ms: Some(1300.0),
                ..live()
            }),
            None,
            None,
        );
        assert_eq!((finished.state, finished.sub.as_str()), ("done", "Moments"));
        assert!(finished.meta.contains("40 frames"));
        assert!(finished.meta.contains("1.3 s"));
        assert_eq!(busy.filter, Some("decider"));
    }

    #[test]
    fn a_node_that_worked_is_not_dimmed_after_the_model_is_turned_off() {
        assert!(
            !decider_node(
                Some(&DeciderLive {
                    state: "off".into(),
                    done: 3,
                    ..live()
                }),
                None,
                None
            )
            .off
        );
    }

    #[test]
    fn the_ingest_decider_node_waits_for_the_bursts_phase_before_it_ticks() {
        let phases = |state: &str| IdentifyPhase {
            name: "peaks".into(),
            done: if state == "done" { 4 } else { 1 },
            total: 4,
            state: state.into(),
        };
        // Every frame answered, but the bursts are still being compared:
        // active, not done.
        assert_eq!(
            decider_node(
                Some(&DeciderLive { done: 40, ..live() }),
                None,
                Some(&phases("running"))
            )
            .state,
            "active"
        );
        assert_eq!(
            decider_node(
                Some(&DeciderLive { done: 40, ..live() }),
                None,
                Some(&phases("done"))
            )
            .state,
            "done"
        );
        // Older snapshots carry no phase: the old rule stands.
        assert_eq!(
            decider_node(Some(&DeciderLive { done: 40, ..live() }), None, None).state,
            "done"
        );
        // A run cut short mid-phase is not a run still working: the node stops
        // pulsing.
        assert_eq!(
            decider_node(
                Some(&DeciderLive { done: 40, ..live() }),
                None,
                Some(&phases("stopped"))
            )
            .state,
            "pending"
        );
        // A cloud service names the node, and the tick still waits for the
        // phase.
        let cloud = "jev-1.13 via OpenCode";
        let serving = decider_node(
            Some(&DeciderLive {
                state: "not_installed".into(),
                done: 40,
                ..live()
            }),
            Some(cloud),
            Some(&phases("running")),
        );
        assert_eq!(
            (serving.off, serving.sub.as_str(), serving.state),
            (false, cloud, "active")
        );
        assert_eq!(
            decider_node(
                Some(&DeciderLive { done: 40, ..live() }),
                Some(cloud),
                Some(&phases("done"))
            )
            .state,
            "done"
        );
    }

    #[test]
    fn decider_node_names_the_serving_cloud_service_never_the_local_not_installed_state() {
        let serving = "jev-1.13 via OpenCode";
        let not_installed = DeciderLive {
            state: "not_installed".into(),
            message: "Not installed yet.".into(),
            ..live()
        };

        let node = decider_node(Some(&not_installed), Some(serving), None);
        assert!(!node.off, "a cloud service is never dimmed");
        assert_eq!(node.sub, serving);
        assert_eq!(node.title, serving);
        assert!(!node.title.to_lowercase().contains("not installed"));
        assert!(!node.title.to_lowercase().contains("not downloaded"));
        assert!(!node.title.to_lowercase().contains("conrod decider"));
    }

    #[test]
    fn without_a_cloud_service_the_decider_node_keeps_the_local_install_state() {
        let not_installed = DeciderLive {
            state: "not_installed".into(),
            ..live()
        };
        assert!(decider_node(Some(&not_installed), None, None).off);
        assert_eq!(
            decider_node(Some(&not_installed), None, None).sub,
            "Moments · not downloaded"
        );
        assert!(
            decider_node(
                Some(&DeciderLive {
                    state: "off".into(),
                    ..live()
                }),
                None,
                None
            )
            .off
        );
    }

    #[test]
    fn the_lane_shows_once_the_model_is_awake_or_has_answered_something() {
        assert!(!decider_active(None));
        assert!(!decider_active(Some(&DeciderLive {
            state: "off".into(),
            ..live()
        })));
        assert!(!decider_active(Some(&live())));
        assert!(decider_active(Some(&DeciderLive {
            state: "loading".into(),
            ..live()
        })));
        assert!(decider_active(Some(&DeciderLive { busy: 1, ..live() })));
        assert!(decider_active(Some(&DeciderLive {
            recent: vec![DeciderResult {
                label: "x".into(),
                thumb: None,
                ms: 1.0,
                tokens: 1,
                ok: true,
                says: Vec::new(),
            }],
            ..live()
        })));
    }

    #[test]
    fn small_formatters() {
        assert_eq!(percent(0.874), "87%");
        assert_eq!(percent(0.004), "<1%");
        assert_eq!(percent(0.0), "0%");
        assert_eq!(percent(2.0), "100%");
        assert_eq!(bar_tone(0.9), "good");
        assert_eq!(bar_tone(0.65), "warn");
        assert_eq!(bar_tone(0.5), "none");
        assert_eq!(ms_words(Some(420.0)), "420 ms");
        assert_eq!(ms_words(Some(1340.0)), "1.3 s");
        assert_eq!(ms_words(None), "");
        assert_eq!(size_words(2_984_435_328.0), "3.0 GB");
        assert_eq!(size_words(672_423_040.0), "672 MB");
        assert_eq!(decider_word("running"), "deciding");
    }

    #[test]
    fn the_settings_card_explains_each_state_and_offers_install_only_where_it_can_work() {
        let status = |extra: DeciderStatus| DeciderStatus {
            state: "not_installed".into(),
            enabled: false,
            installed: false,
            needs_install: true,
            download_bytes: 2_984_435_328,
            ..extra
        };
        let fresh = status_line(Some(&status(DeciderStatus::default())));
        assert_eq!(fresh.title, "Not downloaded");
        assert!(fresh.detail.contains("3.0 GB"));
        assert!(can_install(Some(&status(DeciderStatus::default()))));
        let low = DeciderStatus {
            state: "no_vram".into(),
            message: "Not enough video memory: 3.0 GB free, needs 4.3 GB.".into(),
            ..status(DeciderStatus::default())
        };
        assert_eq!(status_line(Some(&low)).tone, "bad");
        assert!(status_line(Some(&low)).detail.contains("3.0 GB free"));
        assert!(!can_install(Some(&low)));
        let no_gpu = DeciderStatus {
            state: "no_gpu".into(),
            gpu: None,
            ..status(DeciderStatus::default())
        };
        assert!(!can_install(Some(&no_gpu)));
        let going = DeciderStatus {
            state: "installing".into(),
            install: Some(crate::types::InstallProgress {
                done: 1_492_000_000,
                total: 2_984_000_000,
            }),
            ..status(DeciderStatus::default())
        };
        assert_eq!(status_line(Some(&going)).title, "Installing… 50%");
        assert!(!can_install(Some(&going)));
        let ready = DeciderStatus {
            state: "ready".into(),
            installed: true,
            needs_install: false,
            download_bytes: 0,
            ..status(DeciderStatus::default())
        };
        assert!(!can_install(Some(&ready)));
        // Off but not installed: install is offered so it can be turned on
        // afterwards.
        assert!(can_install(Some(&DeciderStatus {
            state: "off".into(),
            ..status(DeciderStatus::default())
        })));
        assert_eq!(status_line(None).title, "Checking…");
    }

    #[test]
    fn the_decider_node_sits_before_vision_and_done_and_only_when_the_engine_reports_the_model() {
        use crate::ingest::{ingest_nodes, IngestNodesInput};
        use crate::subjects::SUBJECTS;
        use crate::types::PipelineStage;

        let stages = vec![
            PipelineStage {
                id: "read".into(),
                label: "Read".into(),
                done: 5,
                total: 10,
                workers_total: 2,
                workers_busy: 1,
                ..Default::default()
            },
            PipelineStage {
                id: "identify".into(),
                label: "Identify".into(),
                done: 0,
                total: 3,
                ..Default::default()
            },
        ];
        let without = ingest_nodes(IngestNodesInput {
            stages: Some(&stages),
            identify: None,
            model: "",
            finished: false,
            decider: None,
            serving: None,
            subject: &SUBJECTS,
            reads: true,
            failed: None,
            identify_order: None,
        });
        assert!(!without.iter().any(|node| node.id == "decider"));
        let off = DeciderLive {
            state: "off".into(),
            ..live()
        };
        let nodes = ingest_nodes(IngestNodesInput {
            stages: Some(&stages),
            identify: None,
            model: "",
            finished: false,
            decider: Some(&off),
            serving: None,
            subject: &SUBJECTS,
            reads: true,
            failed: None,
            identify_order: None,
        });
        let ids: Vec<&str> = nodes.iter().map(|node| node.id.as_str()).collect();
        assert_eq!(&ids[ids.len() - 3..], ["decider", "vision", "done"]);
        assert_eq!(
            nodes
                .iter()
                .find(|node| node.id == "decider")
                .expect("decider")
                .filter
                .as_deref(),
            Some("decider")
        );
        assert_eq!(
            nodes
                .iter()
                .map(|node| node.number.clone())
                .collect::<Vec<_>>(),
            (1..=nodes.len())
                .map(|i| format!("{i:02}"))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn the_identify_flow_puts_decider_after_read_and_before_vision_matching_engine_order() {
        use crate::ingest::identify_nodes;
        use crate::subjects::SUBJECTS;
        use crate::types::{DeciderAsk, DeciderCurrent};

        let asking = DeciderLive {
            state: "running".into(),
            busy: 1,
            done: 12,
            avg_ms: Some(340.0),
            current: Some(DeciderCurrent {
                label: "a.CR3".into(),
                thumb: None,
                queued: false,
                elapsed_ms: 10.0,
                asking: vec![DeciderAsk {
                    id: "m_wheel_lift".into(),
                    kind: "noul".into(),
                    text: "Is a wheel off the ground?".into(),
                    options: 2,
                }],
            }),
            ..live()
        };
        let snapshot = IdentifyLive {
            stage: "vision".into(),
            state: "running".into(),
            ..Default::default()
        };
        let nodes = identify_nodes(
            Some(&snapshot),
            "qwen",
            Some(&asking),
            None,
            &SUBJECTS,
            None,
        );
        assert_eq!(nodes.len(), 7);
        assert_eq!(
            nodes.iter().map(|n| n.label.clone()).collect::<Vec<_>>(),
            [
                "Load",
                "Crop",
                "Read",
                "Decider",
                "Vision",
                "Entry list",
                "Result"
            ]
        );
        let node = &nodes[3];
        assert_eq!(node.label, "Decider");
        assert_eq!(node.sub, "Is a wheel off the ground?");
        assert_eq!(node.state, "active");
        assert!(node.meta.contains("12 frames"));
        assert!(node.meta.contains("340 ms/frame"));
        assert_eq!(
            nodes.iter().map(|n| n.number.clone()).collect::<Vec<_>>(),
            ["01", "02", "03", "04", "05", "06", "07"]
        );
        // Once it has answered, the node keeps the frame count and adds its
        // pick.
        let answered = identify_nodes(
            Some(&IdentifyLive {
                stage: "vision".into(),
                ..Default::default()
            }),
            "qwen",
            Some(&DeciderLive {
                done: 30,
                avg_ms: Some(900.0),
                recent: vec![DeciderResult {
                    label: "a.CR3".into(),
                    ms: 900.0,
                    tokens: 900,
                    ok: true,
                    says: vec![DeciderSaid {
                        id: "m_wheel_lift".into(),
                        kind: "noul".into(),
                        text: "Is a wheel off the ground?".into(),
                        label: "yes".into(),
                        p: 0.91,
                        bars: Vec::new(),
                    }],
                    ..Default::default()
                }],
                ..live()
            }),
            None,
            &SUBJECTS,
            None,
        );
        assert_eq!(answered[3].state, "done");
        assert!(answered[3].meta.contains("30 frames"));
        assert!(answered[3].meta.contains("yes 91%"));
        // Off: the node is dimmed and says why, never empty.
        let off = identify_nodes(
            Some(&snapshot),
            "qwen",
            Some(&DeciderLive {
                state: "off".into(),
                ..live()
            }),
            None,
            &SUBJECTS,
            None,
        );
        assert!(off[3].off);
        assert_eq!(off[3].sub, "off");
        // No decider in the snapshot: the original six nodes are unchanged.
        assert_eq!(
            identify_nodes(Some(&snapshot), "qwen", None, None, &SUBJECTS, None).len(),
            6
        );
        // Custom workflow order reorders READ, DECIDER and VISION in the
        // flowchart.
        let order = [
            "vision".to_string(),
            "ocr".to_string(),
            "decision".to_string(),
        ];
        let custom = identify_nodes(
            Some(&snapshot),
            "qwen",
            Some(&asking),
            None,
            &SUBJECTS,
            Some(&order),
        );
        assert_eq!(
            custom.iter().map(|n| n.label.clone()).collect::<Vec<_>>(),
            [
                "Load",
                "Crop",
                "Vision",
                "Read",
                "Decider",
                "Entry list",
                "Result"
            ]
        );
    }

    #[test]
    fn a_re_run_shows_the_decider_for_its_own_remaining_work_and_a_stopped_run_is_not_finished() {
        use crate::ingest::identify_nodes;
        use crate::subjects::SUBJECTS;

        let snapshot = IdentifyLive {
            stage: "vision".into(),
            state: "stopped".into(),
            phase: Some(IdentifyPhase {
                name: "moments".into(),
                done: 0,
                total: 3,
                state: "stopped".into(),
            }),
            ..Default::default()
        };
        let node = &identify_nodes(
            Some(&snapshot),
            "qwen",
            Some(&DeciderLive { done: 12, ..live() }),
            None,
            &SUBJECTS,
            None,
        )[3];
        assert_eq!(
            node.state, "pending",
            "work left undone is not a finished run"
        );
        assert_eq!(
            node.sub, "Judging moments 0/3",
            "the count is the frames this run has left"
        );
    }

    // Not ported: the JS test `the settings page has the decision toggle, and
    // no precision override, in the AI models section` asserts on
    // `settings.mjs` (`SECTIONS` / `FIELDS`), which is lane P4's file and does
    // not exist in the Rust tree yet.
}
