//! A small library in a temp directory, for the tests of the album operations.
use crate::desktop::Desktop;
use crate::lock;
use conrod_core::model_size::{ModelSize, SizeChoice};
use conrod_core::models;
use conrod_core::settings::Settings;
use rusqlite::{params, types::FromSql, Connection, Params};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, MutexGuard};

pub struct Lib {
    d: Option<Arc<Desktop>>,
    pub root: PathBuf,
    pub job: i64,
}

impl Lib {
    pub fn new(tag: &str) -> Lib {
        static N: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "conrod-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        let d = Desktop::open(root.clone()).unwrap();
        let job = conrod_store::create_job(
            &lock(&d.db),
            &root,
            Some("Test"),
            &json!(Settings::default()),
        )
        .unwrap();
        Lib {
            d: Some(d),
            root,
            job,
        }
    }

    pub fn d(&self) -> &Arc<Desktop> {
        self.d.as_ref().unwrap()
    }

    pub fn run(&self, action: &str, args: Value) -> Result<Value, String> {
        self.d().dispatch(action, args)
    }

    pub fn db(&self) -> MutexGuard<'_, Connection> {
        lock(&self.d().db)
    }

    pub fn sql(&self, sql: &str, args: impl Params) {
        self.db().execute(sql, args).unwrap();
    }

    pub fn one<T: FromSql>(&self, sql: &str, args: impl Params) -> T {
        self.db().query_row(sql, args, |r| r.get(0)).unwrap()
    }

    /// A scanned 6000x4000 frame of this album, in `burst`.
    pub fn frame(&self, name: &str, burst: Option<i64>) -> i64 {
        let db = self.db();
        db.execute(
            "INSERT INTO images(job_id,path,status,width,height,burst_key) VALUES(?,?,'done',6000,4000,?)",
            params![self.job, self.root.join(name).to_string_lossy(), burst],
        )
        .unwrap();
        db.last_insert_rowid()
    }

    /// A subject well inside the frame with this rating (and sharpness).
    pub fn detection(&self, image: i64, region: &str, rating: f64) -> i64 {
        let db = self.db();
        let cls = if region == "vehicle" { "car" } else { region };
        db.execute(
            "INSERT INTO detections(image_id,x1,y1,x2,y2,cls,conf,sharpness,rating,region_type) VALUES(?,1000,1000,3000,2000,?,0.9,?,?,?)",
            params![image, cls, rating, rating, region],
        )
        .unwrap();
        db.last_insert_rowid()
    }

    /// Wait for the album's background operation to end. Model loading on a
    /// A busy machine (full suite in parallel, a build running beside it) can
    /// hold a background operation for far longer than a minute.
    pub fn wait_idle(&self) {
        for _ in 0..9600 {
            if lock(&self.d().operations).is_empty() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        let pending: Vec<_> = lock(&self.d().operations).keys().cloned().collect();
        panic!("the background operation did not finish; still pending: {pending:?}");
    }

    /// The newest task whose label starts with `label`.
    pub fn task(&self, label: &str) -> Value {
        let tasks = self.d().status()["tasks"].clone();
        tasks
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["label"].as_str().is_some_and(|l| l.starts_with(label)))
            .cloned()
            .unwrap_or_else(|| panic!("no task {label}: {tasks}"))
    }
}

impl Drop for Lib {
    fn drop(&mut self) {
        self.d.take();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Pin the model-size choice to Best for one test, restoring it after.
/// `current_variant` otherwise follows the host's free VRAM once another
/// test has registered the probe, which made the pack tests expect the
/// Best pair on one machine and the Smaller pair on another.
pub struct PinBestSize(SizeChoice);

impl PinBestSize {
    pub fn new() -> PinBestSize {
        let prev = models::size_choice();
        models::set_size_choice(SizeChoice::Fixed(ModelSize::Best));
        PinBestSize(prev)
    }
}

impl Drop for PinBestSize {
    fn drop(&mut self) {
        models::set_size_choice(self.0);
    }
}

/// A vision service on loopback that is rate limited for an hour until
/// `limited` is cleared, then names a Porsche 911.
pub struct RateLimited {
    pub host: String,
    pub limited: Arc<AtomicBool>,
    pub asked: Arc<AtomicUsize>,
    done: Arc<AtomicBool>,
}

impl RateLimited {
    pub fn start() -> RateLimited {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let host = format!("http://{}", listener.local_addr().unwrap());
        let (limited, asked, done) = (
            Arc::new(AtomicBool::new(true)),
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicBool::new(false)),
        );
        let (is_limited, count, over) = (limited.clone(), asked.clone(), done.clone());
        std::thread::spawn(move || {
            while !over.load(Ordering::Relaxed) {
                let Ok((mut stream, _)) = listener.accept() else {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                    continue;
                };
                stream.set_nonblocking(false).ok();
                let (is_limited, count) = (is_limited.clone(), count.clone());
                std::thread::spawn(move || {
                    let mut request = Vec::new();
                    let mut buf = [0u8; 8192];
                    loop {
                        let n = stream.read(&mut buf).unwrap_or(0);
                        request.extend_from_slice(&buf[..n]);
                        let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") else {
                            if n == 0 {
                                return;
                            }
                            continue;
                        };
                        let head = String::from_utf8_lossy(&request[..end]).to_lowercase();
                        let length = head
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length:"))
                            .and_then(|v| v.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        if n == 0 || request.len() >= end + 4 + length {
                            break;
                        }
                    }
                    count.fetch_add(1, Ordering::SeqCst);
                    let (status, extra, body) = if is_limited.load(Ordering::SeqCst) {
                        (429, "Retry-After: 3600\r\n", "{}".to_string())
                    } else {
                        let reply = json!({"make": "Porsche", "model": "911", "confidence": 0.9});
                        (
                            200,
                            "",
                            json!({"choices": [{"message": {"content": reply.to_string()}}]})
                                .to_string(),
                        )
                    };
                    let head = format!(
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(body.as_bytes());
                });
            }
        });
        RateLimited {
            host,
            limited,
            asked,
            done,
        }
    }

    /// Make this the album's only vision service.
    pub fn serve(&self, lib: &Lib) {
        lib.run(
            "save_settings",
            json!({"vlm_services": [{
                "id": "slow", "provider": "opencode", "model": "m",
                "host": self.host, "api_key": "sk-test-secret-key-1234",
                "enabled": true
            }]}),
        )
        .unwrap();
    }
}

impl Drop for RateLimited {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Relaxed);
    }
}

pub const WAITING: &str =
    "Waiting for OpenCode: it asked Conrod to slow down. Trying again in 1 hour.";

impl Lib {
    /// How many times the activity log holds exactly `line`.
    pub fn said(&self, line: &str) -> usize {
        self.d()
            .hub
            .log()
            .iter()
            .filter(|logged| logged.as_str() == line)
            .count()
    }

    pub fn until_said(&self, line: &str) {
        let start = std::time::Instant::now();
        while self.said(line) == 0 {
            assert!(
                start.elapsed() < std::time::Duration::from_secs(30),
                "the run never said {line:?}: {:?} {:?}",
                self.d().hub.log(),
                self.d().status()["tasks"]
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

pub fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = std::time::Instant::now();
    while !done() {
        assert!(
            start.elapsed() < std::time::Duration::from_secs(60),
            "{what}"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}
