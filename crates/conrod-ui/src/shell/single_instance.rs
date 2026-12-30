// SPDX-License-Identifier: AGPL-3.0-or-later

//! One Conrod per data folder: a second launch hands the request to the first
//! and exits.
//!
//! React used Tauri's single-instance plugin: a second launch focused the
//! running window instead of opening another. The Slint window has no Tauri,
//! so it keeps the plugin's shape itself: a per-data-root guard (a named
//! mutex on Windows, `Local\Conrod-<hash(data_root)>` as the plan spells it,
//! or a socket in the data folder elsewhere) and a channel the second launch
//! writes a focus request to. The first instance owns the window; only it can
//! show it, so the request is answered on its own event loop.

use std::path::{Path, PathBuf};

use slint::ComponentHandle;

use crate::App;

/// What a second launch asks the first for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    /// Show, restore and focus the window.
    Focus,
}

/// The bytes of the wire message for a request.
pub fn message(request: Request) -> &'static [u8] {
    match request {
        Request::Focus => b"focus",
    }
}

/// Read a request back. Unknown or empty messages are `None` and ignored: a
/// stale socket may carry anything.
pub fn parse_message(bytes: &[u8]) -> Option<Request> {
    match std::str::from_utf8(bytes).ok()?.trim() {
        "focus" => Some(Request::Focus),
        _ => None,
    }
}

/// The instance key: FNV-1a over the data root's normalised path. Stable
/// across processes and builds (unlike `DefaultHasher`), so the mutex and the
/// pipe of one data folder meet.
pub fn key(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// The data root's own name in the key: canonical when it exists, and
/// lower-case on Windows, where paths compare without case.
pub fn normalized(root: &Path) -> String {
    let path = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let text = path.to_string_lossy().into_owned();
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text
    }
}

/// The mutex's name: the local session namespace, so two users on one machine
/// each have their own instance.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn mutex_name(key: u64) -> String {
    format!(r"Local\Conrod-{key:016x}")
}

/// The focus channel's name.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn pipe_name(key: u64) -> String {
    format!(r"\\.\pipe\Conrod-{key:016x}")
}

/// The socket in the data folder, for the desktops without named objects.
#[cfg_attr(not(unix), allow(dead_code))]
pub fn socket_path(root: &Path) -> PathBuf {
    root.join("conrod-ui.sock")
}

/// Who this launch is.
pub enum Claim {
    /// No Conrod was running: this one owns the window.
    First(Instance),
    /// Another Conrod was running, it was asked to focus, and this launch is
    /// done.
    Second,
}

/// The guard the first instance holds for the run's life, and the focus
/// listener it starts once the window exists.
pub struct Instance {
    #[cfg(unix)]
    listener: std::cell::RefCell<Option<std::os::unix::net::UnixListener>>,
    #[cfg(unix)]
    path: PathBuf,
    #[cfg(windows)]
    #[allow(dead_code)]
    mutex: windows::Win32::Foundation::HANDLE,
    #[cfg(windows)]
    pipe: String,
    #[cfg(not(any(unix, windows)))]
    none: (),
}

#[cfg(unix)]
impl Drop for Instance {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Claim the data folder, or hand the launch to the instance that has it.
pub fn claim(root: &Path) -> Result<Claim, String> {
    std::fs::create_dir_all(root)
        .map_err(|error| format!("creating {}: {error}", root.display()))?;
    let key = key(&normalized(root));
    #[cfg(unix)]
    {
        let _ = key;
        unix::claim(root)
    }
    #[cfg(windows)]
    {
        let _ = root;
        win32::claim(key)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (root, key);
        Ok(Claim::First(Instance { none: () }))
    }
}

impl Instance {
    /// Start answering focus requests. Call once the window exists: the
    /// request arrives on a listener thread and runs on the event loop.
    pub fn listen(&self, app: &App) {
        let weak = app.as_weak();
        let notify = move || {
            let weak = weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(app) = weak.upgrade() {
                    crate::tray::focus(&app);
                    // Lightroom may have written while no start was running:
                    // a second launch is when it asks again.
                    crate::screens::lightroom_requests::fetch_now(&app);
                }
            });
        };
        #[cfg(unix)]
        {
            let Some(listener) = self.listener.borrow_mut().take() else {
                return;
            };
            std::thread::Builder::new()
                .name("conrod-focus".into())
                .spawn(move || {
                    for stream in listener.incoming() {
                        let Ok(mut stream) = stream else {
                            continue;
                        };
                        let mut buf = [0u8; 16];
                        use std::io::Read;
                        let read = stream.read(&mut buf).unwrap_or(0);
                        if parse_message(&buf[..read]) == Some(Request::Focus) {
                            notify();
                        }
                    }
                })
                .ok();
        }
        #[cfg(windows)]
        {
            let pipe = self.pipe.clone();
            std::thread::Builder::new()
                .name("conrod-focus".into())
                .spawn(move || win32::serve(&pipe, notify))
                .ok();
        }
        #[cfg(not(any(unix, windows)))]
        let _ = notify;
    }
}

#[cfg(unix)]
mod unix {
    use std::io::{ErrorKind, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::Path;
    use std::time::Duration;

    use super::{message, socket_path, Claim, Instance, Request};

    pub fn claim(root: &Path) -> Result<Claim, String> {
        let path = socket_path(root);
        if ask(&path).is_some() {
            return Ok(Claim::Second);
        }
        // Nothing answered: the file is a crash's leftover (a live instance
        // never leaves its socket unanswered), so it is ours to replace.
        let _ = std::fs::remove_file(&path);
        match UnixListener::bind(&path) {
            Ok(listener) => Ok(Claim::First(Instance {
                listener: std::cell::RefCell::new(Some(listener)),
                path,
            })),
            Err(error) => {
                // The other instance won the race between the remove and the
                // bind: try it once more before giving up.
                if ask(&path).is_some() {
                    Ok(Claim::Second)
                } else {
                    Err(format!("{}: {error}", path.display()))
                }
            }
        }
    }

    /// Ask the instance that owns `path` to focus, if one is there. A refused
    /// or missing socket is `None` at once; transient errors are retried for a
    /// moment.
    fn ask(path: &Path) -> Option<()> {
        for _ in 0..20 {
            match UnixStream::connect(path) {
                Ok(mut stream) => {
                    let _ = stream.write_all(message(Request::Focus));
                    return Some(());
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        ErrorKind::ConnectionRefused | ErrorKind::NotFound
                    ) =>
                {
                    return None;
                }
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
        None
    }
}

#[cfg(windows)]
mod win32 {
    use std::time::Duration;

    use windows::core::HSTRING;
    use windows::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, ERROR_PIPE_CONNECTED, HANDLE,
        INVALID_HANDLE_VALUE,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_WRITE,
        FILE_SHARE_NONE, OPEN_EXISTING,
    };
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, WaitNamedPipeW, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE,
        PIPE_WAIT,
    };
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;

    use super::{message, mutex_name, parse_message, pipe_name, Claim, Instance, Request};

    pub fn claim(key: u64) -> Result<Claim, String> {
        let name = HSTRING::from(mutex_name(key));
        // SAFETY: a plain named mutex, no security attributes, not owned.
        let mutex = unsafe { CreateMutexW(None, false, &name) }
            .map_err(|error| format!("the single-instance mutex: {error}"))?;
        // SAFETY: reads this thread's last error, set by CreateMutexW.
        let exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        if exists {
            // SAFETY: the handle is this call's own.
            unsafe {
                let _ = CloseHandle(mutex);
            }
            send_focus(key);
            return Ok(Claim::Second);
        }
        Ok(Claim::First(Instance {
            mutex,
            pipe: pipe_name(key),
        }))
    }

    /// The second launch: hand the request to the first and go. It retries for
    /// a few seconds because the first may still be creating its pipe.
    fn send_focus(key: u64) {
        let name = HSTRING::from(pipe_name(key));
        let mut ready = false;
        for _ in 0..50 {
            // SAFETY: the name is a live HSTRING for the call.
            if unsafe { WaitNamedPipeW(&name, 100) }.as_bool() {
                ready = true;
                break;
            }
        }
        if !ready {
            return;
        }
        // The first instance is about to show its window: let it take the
        // foreground, which Windows otherwise keeps from a background process.
        // SAFETY: ASFW_ANY is a documented sentinel.
        unsafe {
            let _ = AllowSetForegroundWindow(u32::MAX);
        }
        // SAFETY: a client handle to the first instance's pipe.
        let Ok(pipe) = (unsafe {
            CreateFileW(
                &name,
                FILE_GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        }) else {
            return;
        };
        let mut written = 0;
        // SAFETY: the handle is open for writing and the message is static.
        unsafe {
            let _ = WriteFile(
                pipe,
                Some(message(Request::Focus)),
                Some(&mut written),
                None,
            );
            let _ = CloseHandle(pipe);
        }
    }

    /// The first instance's side: one pipe instance at a time, each request
    /// read whole and answered.
    pub fn serve(pipe: &str, notify: impl Fn() + Send + 'static) {
        let name = HSTRING::from(pipe);
        loop {
            // SAFETY: one blocking, byte-mode server instance; the name is a
            // live HSTRING for the call.
            let handle = unsafe {
                CreateNamedPipeW(
                    &name,
                    windows::Win32::Storage::FileSystem::PIPE_ACCESS_INBOUND,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                    1,
                    0,
                    64,
                    0,
                    None,
                )
            };
            if handle.is_invalid() || handle == INVALID_HANDLE_VALUE || handle == HANDLE::default()
            {
                std::thread::sleep(Duration::from_millis(250));
                continue;
            }
            // SAFETY: the server handle is open; a client connects (the second
            // launch) and the call returns.
            let connected = match unsafe { ConnectNamedPipe(handle, None) } {
                Ok(()) => true,
                Err(ref e) if *e == windows::core::Error::from(ERROR_PIPE_CONNECTED) => true,
                Err(_) => false,
            };
            if connected {
                let mut buf = [0u8; 16];
                let mut read = 0;
                // SAFETY: the buffer is this call's and the handle is connected.
                let ok = unsafe { ReadFile(handle, Some(&mut buf), Some(&mut read), None) }.is_ok();
                if ok && parse_message(&buf[..read as usize]) == Some(Request::Focus) {
                    notify();
                }
            }
            // SAFETY: this server instance is done.
            unsafe {
                let _ = CloseHandle(handle);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_is_stable_and_follows_the_root() {
        // FNV-1a of "" is the offset basis; each root gets its own.
        assert_eq!(key(""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(key("/home/a/.conrod"), key("/home/a/.conrod"));
        assert_ne!(key("/home/a/.conrod"), key("/home/a/.conrod-dev"));
    }

    #[test]
    fn the_names_carry_the_key_in_hex() {
        assert_eq!(mutex_name(0x1234), r"Local\Conrod-0000000000001234");
        assert_eq!(pipe_name(0x1234), r"\\.\pipe\Conrod-0000000000001234");
    }

    #[test]
    fn the_socket_lives_in_the_data_folder() {
        assert_eq!(
            socket_path(Path::new("/data")),
            Path::new("/data/conrod-ui.sock")
        );
    }

    #[test]
    fn a_root_normalises_to_one_name() {
        let dir = std::env::temp_dir().join(format!("conrod-instance-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let direct = normalized(&dir);
        let dotted = normalized(&dir.join("."));
        assert_eq!(direct, dotted);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn only_a_focus_message_is_a_request() {
        assert_eq!(parse_message(b"focus"), Some(Request::Focus));
        assert_eq!(parse_message(b"focus\n"), Some(Request::Focus));
        assert_eq!(parse_message(b""), None);
        assert_eq!(parse_message(b"open"), None);
        assert_eq!(parse_message(&[0xff, 0xfe]), None);
        assert_eq!(message(Request::Focus), b"focus");
    }
}
