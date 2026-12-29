// SPDX-License-Identifier: AGPL-3.0-or-later

//! The notification-area icon: its menu (open the window, quit), its tooltip
//! while a scan runs, and a left click that brings the window back.
//!
//! React's tray was built in `crates/conrod-app/src/main.rs` with Tauri's
//! `TrayIconBuilder`; the Slint window uses Slint's own `SystemTrayIcon`
//! (`Tray` in `ui/app.slint`), which is a top-level component: it has no window
//! of its own, only the icon, its menu and its tooltip. The tooltip's words are
//! `tray_tooltip(&worker)` from that file, ported here as [`tooltip`].

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use slint::{ComponentHandle, Model};

use crate::{App, Shell, Status, Tray};

/// One task as the tray and the taskbar read it: the Slint `Task` without the
/// fields neither uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskView {
    pub label: String,
    pub state: TaskState,
    pub done: u64,
    pub total: u64,
}

/// The engine's task states (`conrod-core/src/tasks.rs`, lowercased into the
/// status JSON).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskState {
    Running,
    Paused,
    Done,
    Failed,
    Cancelled,
}

impl TaskState {
    pub fn parse(word: &str) -> TaskState {
        match word {
            "running" => TaskState::Running,
            "paused" => TaskState::Paused,
            "failed" => TaskState::Failed,
            "cancelled" => TaskState::Cancelled,
            _ => TaskState::Done,
        }
    }

    pub fn busy(self) -> bool {
        matches!(self, TaskState::Running | TaskState::Paused)
    }
}

/// The tasks in the window's `Status` global, in the engine's order.
pub fn tasks(status: &Status) -> Vec<TaskView> {
    status
        .get_tasks()
        .iter()
        .map(|task| TaskView {
            label: task.label.to_string(),
            state: TaskState::parse(&task.state),
            done: task.done.max(0) as u64,
            total: task.total.max(0) as u64,
        })
        .collect()
}

/// The tray tooltip's name: the dev copy stays unmistakable even while its
/// window is hidden.
pub fn name(dev: bool) -> &'static str {
    if dev {
        "Conrod [DEV]"
    } else {
        "Conrod"
    }
}

/// The tooltip: the running (or paused) task and its share, the last failure,
/// or just the name. Exactly `tray_tooltip` from `crates/conrod-app`.
pub fn tooltip(name: &str, tasks: &[TaskView]) -> String {
    let Some(task) = tasks.iter().find(|task| task.state.busy()) else {
        if tasks.iter().any(|task| task.state == TaskState::Failed) {
            return format!("{name} · Error");
        }
        return format!("{name} · Ready");
    };
    let state = if task.state == TaskState::Paused {
        "Paused"
    } else {
        "Running"
    };
    match task.total {
        0 => format!("{name} · {state}: {}", task.label),
        total => format!(
            "{name} · {state}: {} · {}%",
            task.label,
            (task.done.saturating_mul(100) / total).min(100)
        ),
    }
}

/// What a tray menu entry does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAction {
    Show,
    Quit,
}

/// One tray menu entry: its action and the English it is translated from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuEntry {
    pub action: MenuAction,
    pub label: &'static str,
}

/// The tray menu, in order: open the window, then quit.
pub fn menu() -> [MenuEntry; 2] {
    [
        MenuEntry {
            action: MenuAction::Show,
            label: "Open Conrod",
        },
        MenuEntry {
            action: MenuAction::Quit,
            label: "Quit",
        },
    ]
}

/// The tray and the timer that keeps its tooltip current: keep it for the
/// run's life, dropping it removes the icon.
#[allow(dead_code)]
pub struct TrayGuard {
    tray: Tray,
    timer: slint::Timer,
}

/// Bring the window back: shown, un-minimised, and focused. The single
/// instance's focus request and the tray's click both land here.
pub fn focus(app: &App) {
    use slint::winit_030::WinitWindowAccessor;
    let window = app.window();
    let _ = window.show();
    window.set_minimized(false);
    let _ = window.with_winit_window(|window| window.focus_window());
    #[cfg(target_os = "windows")]
    {
        // Another process asked (the second instance): Windows only lets the
        // foreground process take the focus, so restore and ask directly.
        use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let _ = window.with_winit_window(|window| {
            let Ok(handle) = window.window_handle() else {
                return;
            };
            let RawWindowHandle::Win32(win32) = handle.as_raw() else {
                return;
            };
            let hwnd = windows::Win32::Foundation::HWND(win32.hwnd.get() as *mut core::ffi::c_void);
            // SAFETY: the HWND is the live window's, from winit.
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(hwnd);
            }
        });
    }
}

/// Put the tray icon up. A desktop with no tray (no notification area, no
/// appindicator) is a quiet `None`, never a failed start-up.
pub fn install(app: &App) -> Option<TrayGuard> {
    let tray = match Tray::new() {
        Ok(tray) => tray,
        Err(error) => {
            eprintln!("Conrod: no tray icon ({error})");
            app.global::<Shell>().set_tray_live(false);
            return None;
        }
    };
    app.global::<Shell>().set_tray_live(true);

    {
        let weak = app.as_weak();
        tray.on_show_requested(move || {
            if let Some(app) = weak.upgrade() {
                focus(&app);
            }
        });
    }
    {
        let weak = app.as_weak();
        tray.on_quit_requested(move || {
            if let Some(app) = weak.upgrade() {
                crate::chrome::quit(&app);
            }
        });
    }
    // The menu's words, translated in Rust so the model above is the one
    // source of the entries (the Slint menu only draws them).
    let entries = menu();
    for entry in entries {
        let label = conrod_view::i18n::t(entry.label, None, None);
        match entry.action {
            MenuAction::Show => tray.set_open_label(label.into()),
            MenuAction::Quit => tray.set_quit_label(label.into()),
        }
    }

    let dev = app.global::<crate::AppState>().get_dev();
    tray.set_tip(name(dev).into());
    let timer = slint::Timer::default();
    {
        let weak = app.as_weak();
        let tray = tray.clone_strong();
        let last_rev = Cell::new(None::<i32>);
        timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(250),
            move || {
                let Some(app) = weak.upgrade() else {
                    return;
                };
                let status = app.global::<Status>();
                let rev = status.get_revision();
                if last_rev.get() == Some(rev) {
                    return;
                }
                last_rev.set(Some(rev));
                let text = tooltip(name(dev), &tasks(&status));
                if tray.get_tip() != text {
                    tray.set_tip(text.into());
                }
            },
        );
    }
    Some(TrayGuard { tray, timer })
}

/// Where the deferred tray and taskbar guards land: keep the slot for the
/// run, dropping it drops the guards and with them the tray icon.
pub type OsPiecesSlot = Rc<RefCell<Option<(Option<TrayGuard>, crate::taskbar::Taskbar)>>>;

/// A tray and taskbar install deferred until the window exists: the slot
/// the guards land in, and the timer that watches for the window. Keep both
/// for the run; dropping the timer before it fires cancels the install.
pub struct DeferredInstall {
    #[allow(dead_code)]
    slot: OsPiecesSlot,
    /// Held for the run: dropping it cancels the deferred install.
    #[allow(dead_code)]
    timer: Rc<slint::Timer>,
}

impl DeferredInstall {
    /// No install pending (a snapshot run takes no tray).
    pub fn empty() -> DeferredInstall {
        DeferredInstall {
            slot: Default::default(),
            timer: Rc::new(slint::Timer::default()),
        }
    }

    /// The slot the guards land in once installed.
    #[cfg(test)]
    pub fn slot(&self) -> OsPiecesSlot {
        self.slot.clone()
    }
}

/// Install the tray icon and the taskbar button once the winit window
/// exists, not now.
///
/// Creating the tray before the window is created leaves the winit
/// backend's one-time appearance query (xdg-desktop-settings, spawned when
/// the platform is bound) never finishing on Linux, and that backend holds
/// the first window uncreated while the query is pending: the process runs
/// and the tray icon even appears, but no window is ever mapped, and
/// asking the tray to show it cannot help because there is no window to
/// show (L81, verified live against KWin: `appearance_pending` stuck true
/// and window creation never reached with the tray installed before the
/// loop or on its first turn; the same run with no tray maps normally).
/// So the install waits until the winit window exists — by then the query
/// has finished and the window is created — polling on a short timer and
/// stopping it once installed. The tray icon appears well under a second
/// after the window instead of before it.
pub fn install_deferred(app: &App) -> DeferredInstall {
    use slint::winit_030::WinitWindowAccessor;

    let slot: OsPiecesSlot = Default::default();
    let timer = Rc::new(slint::Timer::default());
    let weak = app.as_weak();
    let inner = slot.clone();
    let watch = timer.clone();
    timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_millis(250),
        move || {
            if inner.borrow().is_some() {
                watch.stop();
                return;
            }
            let Some(app) = weak.upgrade() else {
                watch.stop();
                return;
            };
            if app.window().with_winit_window(|_| ()).is_some() {
                let tray = install(&app);
                let taskbar = crate::taskbar::install(&app);
                *inner.borrow_mut() = Some((tray, taskbar));
                watch.stop();
            }
        },
    );
    DeferredInstall { slot, timer }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(label: &str, state: TaskState, done: u64, total: u64) -> TaskView {
        TaskView {
            label: label.to_string(),
            state,
            done,
            total,
        }
    }

    #[test]
    fn the_tooltip_names_the_running_task_and_its_share() {
        let tasks = [
            task("Culling photos", TaskState::Running, 12, 48),
            task("Old job", TaskState::Done, 10, 10),
        ];
        assert_eq!(
            tooltip("Conrod", &tasks),
            "Conrod · Running: Culling photos · 25%"
        );
    }

    #[test]
    fn a_paused_task_says_paused_and_an_unknown_total_has_no_percent() {
        let paused = [task("Identifying", TaskState::Paused, 3, 9)];
        assert_eq!(
            tooltip("Conrod", &paused),
            "Conrod · Paused: Identifying · 33%"
        );
        let open = [task("Writing metadata", TaskState::Running, 3, 0)];
        assert_eq!(
            tooltip("Conrod", &open),
            "Conrod · Running: Writing metadata"
        );
    }

    #[test]
    fn idle_is_ready_and_a_failure_is_an_error() {
        assert_eq!(tooltip("Conrod", &[]), "Conrod · Ready");
        let failed = [task("Culling photos", TaskState::Failed, 1, 2)];
        assert_eq!(tooltip("Conrod", &failed), "Conrod · Error");
        // A running task outranks an old failure.
        let both = [
            task("Old", TaskState::Failed, 0, 0),
            task("Culling photos", TaskState::Running, 1, 4),
        ];
        assert_eq!(
            tooltip("Conrod", &both),
            "Conrod · Running: Culling photos · 25%"
        );
    }

    #[test]
    fn the_dev_copy_is_named_in_the_tooltip() {
        assert_eq!(name(true), "Conrod [DEV]");
        assert_eq!(name(false), "Conrod");
        assert_eq!(tooltip(name(true), &[]), "Conrod [DEV] · Ready");
    }

    #[test]
    fn the_menu_opens_the_window_first_and_quits_second() {
        let menu = menu();
        assert_eq!(menu.len(), 2);
        assert_eq!(menu[0].action, MenuAction::Show);
        assert_eq!(menu[1].action, MenuAction::Quit);
        assert!(menu.iter().all(|entry| !entry.label.is_empty()));
        assert_ne!(menu[0].action, menu[1].action);
    }

    #[test]
    fn deferred_install_waits_for_the_window() {
        // The tray must not be created before the winit window exists: on
        // Linux that wedges the backend's appearance query and the main
        // window is then never created (L81). The guard lands in the slot
        // only once a tick sees the window, so nothing is installed here.
        let app = crate::testing::window();
        let deferred = install_deferred(&app);
        assert!(
            deferred.slot().borrow().is_none(),
            "the tray waits for the window"
        );
    }

    #[test]
    fn task_states_parse_from_the_engines_words() {
        assert_eq!(TaskState::parse("running"), TaskState::Running);
        assert_eq!(TaskState::parse("paused"), TaskState::Paused);
        assert_eq!(TaskState::parse("failed"), TaskState::Failed);
        assert_eq!(TaskState::parse("cancelled"), TaskState::Cancelled);
        assert_eq!(TaskState::parse("done"), TaskState::Done);
        assert!(TaskState::Running.busy());
        assert!(!TaskState::Done.busy());
    }
}
