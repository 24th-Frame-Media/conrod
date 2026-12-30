// SPDX-License-Identifier: AGPL-3.0-or-later

//! The taskbar button during a scan: its progress bar and state, and the
//! flash when the work ends.
//!
//! React's `crates/conrod-app/src/main.rs` mirrored the task hub onto the
//! window with Tauri's `set_progress_bar`; on Windows that is `ITaskbarList3`.
//! The Slint window owns the HWND through winit, so the same interface is
//! driven here directly, with the same task choice as `taskbar(&worker)`.
//! Other desktops have no such button: the model still runs (and is tested),
//! the platform part is a no-op.

use crate::tray::{TaskState, TaskView};

/// What the taskbar button shows.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgressState {
    /// No bar: nothing is running.
    None,
    Normal,
    Paused,
}

/// The bar's state and share done, 0 to 100.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TaskProgress {
    pub state: ProgressState,
    pub percent: u32,
}

/// The task the button follows: the first running or paused scan, identify or
/// write with a known total, exactly as `taskbar(&worker)` found it.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn progress(tasks: &[TaskView]) -> TaskProgress {
    let active = tasks.iter().find(|task| {
        task.total > 0
            && task.state.busy()
            && ["Culling", "Identifying", "Writing"]
                .iter()
                .any(|prefix| task.label.starts_with(prefix))
    });
    match active {
        Some(task) => TaskProgress {
            state: if task.state == TaskState::Paused {
                ProgressState::Paused
            } else {
                ProgressState::Normal
            },
            percent: ((task.done.saturating_mul(100)) / task.total).min(100) as u32,
        },
        None => TaskProgress {
            state: ProgressState::None,
            percent: 0,
        },
    }
}

#[cfg(windows)]
pub use platform::Taskbar;

#[cfg(not(windows))]
pub struct Taskbar;

/// Put the taskbar button under the window's progress. Call once, after the
/// window is shown (the HWND exists from then on).
#[cfg(windows)]
pub fn install(app: &crate::App) -> Taskbar {
    platform::install(app)
}

/// Nothing to drive on this desktop.
#[cfg(not(windows))]
pub fn install(_app: &crate::App) -> Taskbar {
    Taskbar
}

#[cfg(windows)]
mod platform {
    use std::cell::Cell;
    use std::rc::Rc;

    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use slint::winit_030::WinitWindowAccessor;
    use slint::ComponentHandle;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        ITaskbarList3, TaskbarList, TBPF_NOPROGRESS, TBPF_NORMAL, TBPF_PAUSED,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        FlashWindowEx, FLASHWINFO, FLASHWINFO_FLAGS, FLASHW_TIMERNOFG, FLASHW_TRAY,
    };

    use super::{progress, ProgressState};
    use crate::tray::tasks;
    use crate::App;

    struct Inner {
        hwnd: HWND,
        /// The shell's taskbar object, when COM gave one.
        button: Option<ITaskbarList3>,
        /// Whether a bar was up on the last sync, so its end flashes once.
        was_running: Cell<bool>,
        /// Last `Status.revision` applied, to skip redundant `TaskView`/COM work.
        last_rev: Cell<Option<i32>>,
    }

    /// The window's taskbar button, kept for the run: dropping it stops the
    /// timer.
    pub struct Taskbar {
        #[allow(dead_code)]
        inner: Rc<Inner>,
        #[allow(dead_code)]
        timer: slint::Timer,
    }

    pub fn install(app: &App) -> Taskbar {
        let hwnd = window_handle(app).unwrap_or_default();
        // The window's thread: winit already initialised COM for drag and
        // drop, so a changed-mode answer is fine and the interface still
        // comes from the apartment that is there.
        // SAFETY: called on the window's own thread, once.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        // SAFETY: the CLSID is the shell's taskbar object; the interface is
        // apartment-bound and used only from this thread.
        let button: Option<ITaskbarList3> =
            unsafe { CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER) }.ok();
        if let Some(button) = &button {
            // SAFETY: a live taskbar interface on this thread.
            let _ = unsafe { button.HrInit() };
        }
        let inner = Rc::new(Inner {
            hwnd,
            button,
            was_running: Cell::new(false),
            last_rev: Cell::new(None),
        });
        let timer = slint::Timer::default();
        {
            let weak = app.as_weak();
            let inner = inner.clone();
            // The same 250 ms as the app's pump, reading the Status global it
            // just wrote, like Tauri's loop read the hub.
            timer.start(
                slint::TimerMode::Repeated,
                std::time::Duration::from_millis(250),
                move || {
                    let Some(app) = weak.upgrade() else {
                        return;
                    };
                    inner.sync(&app);
                },
            );
        }
        Taskbar { inner, timer }
    }

    fn window_handle(app: &App) -> Option<HWND> {
        app.window().with_winit_window(|window| {
            let handle = window.window_handle().ok()?;
            let RawWindowHandle::Win32(win32) = handle.as_raw() else {
                return None;
            };
            Some(HWND(win32.hwnd.get() as *mut core::ffi::c_void))
        })?
    }

    impl Inner {
        fn sync(&self, app: &App) {
            let Some(button) = &self.button else {
                return;
            };
            let status = app.global::<crate::Status>();
            let rev = status.get_revision();
            if self.last_rev.get() == Some(rev) {
                return;
            }
            self.last_rev.set(Some(rev));
            let progress = progress(&tasks(&status));
            // SAFETY: the HWND is this window's and the interface is this
            // thread's; both stay alive for the run.
            unsafe {
                match progress.state {
                    ProgressState::None => {
                        let _ = button.SetProgressState(self.hwnd, TBPF_NOPROGRESS);
                    }
                    ProgressState::Normal => {
                        let _ = button.SetProgressState(self.hwnd, TBPF_NORMAL);
                        let _ = button.SetProgressValue(self.hwnd, progress.percent as u64, 100);
                    }
                    ProgressState::Paused => {
                        let _ = button.SetProgressState(self.hwnd, TBPF_PAUSED);
                        let _ = button.SetProgressValue(self.hwnd, progress.percent as u64, 100);
                    }
                }
            }
            let running = progress.state != ProgressState::None;
            if self.was_running.get() && !running {
                self.flash();
            }
            self.was_running.set(running);
        }

        /// The end of a scan flashes the button a few times, as Tauri's
        /// `set_progress_bar` did with the window's attention.
        fn flash(&self) {
            let info = FLASHWINFO {
                cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
                hwnd: self.hwnd,
                dwFlags: FLASHWINFO_FLAGS(FLASHW_TRAY.0 | FLASHW_TIMERNOFG.0),
                uCount: 3,
                dwTimeout: 0,
            };
            // SAFETY: a filled FLASHWINFO for this window.
            unsafe {
                let _ = FlashWindowEx(&info);
            }
        }
    }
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
    fn a_running_scan_fills_the_button() {
        let tasks = [
            task("Culling photos", TaskState::Running, 30, 120),
            task("Old job", TaskState::Done, 10, 10),
        ];
        assert_eq!(
            progress(&tasks),
            TaskProgress {
                state: ProgressState::Normal,
                percent: 25
            }
        );
    }

    #[test]
    fn a_paused_scan_pauses_the_button() {
        let tasks = [task("Identifying", TaskState::Paused, 1, 3)];
        assert_eq!(
            progress(&tasks),
            TaskProgress {
                state: ProgressState::Paused,
                percent: 33
            }
        );
    }

    #[test]
    fn idle_and_unrelated_work_leave_no_bar() {
        assert_eq!(
            progress(&[]),
            TaskProgress {
                state: ProgressState::None,
                percent: 0
            }
        );
        // A model download is not a scan: Tauri followed only these three.
        let other = [task("Downloading model", TaskState::Running, 5, 10)];
        assert_eq!(progress(&other).state, ProgressState::None);
        // An unknown total has no share to show.
        let open = [task("Culling photos", TaskState::Running, 0, 0)];
        assert_eq!(progress(&open).state, ProgressState::None);
    }

    #[test]
    fn the_percent_never_passes_a_hundred() {
        let over = [task("Writing metadata", TaskState::Running, 12, 10)];
        assert_eq!(progress(&over).percent, 100);
    }
}
