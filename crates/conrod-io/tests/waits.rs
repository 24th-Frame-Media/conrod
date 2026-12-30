//! One run's workers share one client: a rate limit holds them all (and only
//! the service that set it), the run says so once, and Stop ends the wait.
//! Every server here is on 127.0.0.1.

use conrod_core::settings::VlmService;
use conrod_io::settings::Settings;
use conrod_io::vlm::{
    describe_with_reply, Clock, RealClock, VlmClient, VlmError, VlmHints, Wait, WaitReason,
    GIVE_UP_AFTER,
};
use conrod_vision::imageops::Rgb;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Barrier, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const KEY: &str = "sk-test-secret-key-1234";
const OPENAI_OK: &str = r#"{"choices":[{"message":{"content":"{\"ok\":true}"}}]}"#;
const OLLAMA_OK: &str = r#"{"response":"{\"ok\":true}"}"#;

type Reply = (u16, Vec<(&'static str, &'static str)>, &'static str);

/// A loopback server that answers each request from `answer` (given how many
/// requests came before it), and counts how many were in flight at once.
struct Fake {
    base: String,
    seen: Arc<AtomicUsize>,
    peak: Arc<AtomicUsize>,
    done: Arc<AtomicBool>,
}

impl Fake {
    fn start(answer: impl Fn(usize) -> Reply + Send + Sync + 'static) -> Fake {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (seen, now, peak, done) = (
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicBool::new(false)),
        );
        let answer = Arc::new(answer);
        let (count, running, highest, stopped) =
            (seen.clone(), now.clone(), peak.clone(), done.clone());
        std::thread::spawn(move || {
            while !stopped.load(Ordering::Relaxed) {
                let Ok((mut stream, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(2));
                    continue;
                };
                stream.set_nonblocking(false).ok();
                let (count, running, highest, answer) = (
                    count.clone(),
                    running.clone(),
                    highest.clone(),
                    answer.clone(),
                );
                std::thread::spawn(move || {
                    read_request(&mut stream);
                    let number = count.fetch_add(1, Ordering::SeqCst);
                    let inside = running.fetch_add(1, Ordering::SeqCst) + 1;
                    highest.fetch_max(inside, Ordering::SeqCst);
                    let (status, headers, body) = answer(number);
                    running.fetch_sub(1, Ordering::SeqCst);
                    let mut head = format!(
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
                        body.len()
                    );
                    for (name, value) in headers {
                        head.push_str(&format!("{name}: {value}\r\n"));
                    }
                    head.push_str("\r\n");
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(body.as_bytes());
                });
            }
        });
        Fake {
            base,
            seen,
            peak,
            done,
        }
    }

    fn seen(&self) -> usize {
        self.seen.load(Ordering::SeqCst)
    }

    fn peak(&self) -> usize {
        self.peak.load(Ordering::SeqCst)
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Relaxed);
    }
}

fn read_request(stream: &mut std::net::TcpStream) {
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
            return;
        }
    }
}

fn limited() -> Reply {
    (429, vec![("Retry-After", "3600")], "{}")
}

fn opencode(host: &str) -> Settings {
    Settings {
        vlm_provider: "opencode".into(),
        vlm_model: "m".into(),
        vlm_host: host.into(),
        vlm_api_key: KEY.into(),
        vlm_timeout: 20.0,
        ..Settings::default()
    }
}

fn ollama(host: &str) -> Settings {
    Settings {
        vlm_provider: "ollama".into(),
        vlm_model: "m".into(),
        vlm_host: host.into(),
        vlm_timeout: 20.0,
        ..Settings::default()
    }
}

fn service(id: &str, host: &str) -> VlmService {
    VlmService {
        id: id.into(),
        provider: "ollama".into(),
        model: "m".into(),
        host: host.into(),
        ..VlmService::default()
    }
}

/// Time stands still and a sleep is a short real nap: every wait lasts until
/// something stops it, and a stop is noticed within a few milliseconds.
struct Frozen;

impl Clock for Frozen {
    fn now(&self) -> f64 {
        0.0
    }
    fn sleep(&self, _seconds: f64) {
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Time only moves when someone sleeps.
#[derive(Default)]
struct Virtual(Mutex<f64>);

impl Clock for Virtual {
    fn now(&self) -> f64 {
        *self.0.lock().unwrap()
    }
    fn sleep(&self, seconds: f64) {
        *self.0.lock().unwrap() += seconds;
    }
}

type Notes = Arc<Mutex<Vec<(String, Option<Wait>)>>>;

/// A client tied to a run whose Stop is the returned flag; `notes` collects
/// what the run is told.
fn run_client(clock: Arc<dyn Clock>) -> (Arc<VlmClient>, Arc<AtomicBool>, Notes) {
    let stop = Arc::new(AtomicBool::new(false));
    let notes: Notes = Arc::default();
    let (watch, told) = (stop.clone(), notes.clone());
    let client = VlmClient::new(clock).for_run(
        Arc::new(move || watch.load(Ordering::Relaxed)),
        Arc::new(move |service, wait| {
            told.lock().unwrap().push((service.to_string(), wait));
        }),
    );
    (Arc::new(client), stop, notes)
}

fn epoch() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

/// A rate limit that ends in `seconds`, as the run is told.
fn slow_down(wait: &Option<Wait>, seconds: f64) {
    let wait = wait.expect("a wait");
    assert_eq!(wait.reason, WaitReason::RateLimited);
    let in_s = wait.until - epoch();
    assert!((seconds - 5.0..=seconds + 1.0).contains(&in_s), "{in_s}");
}

fn ask(client: &VlmClient, settings: &Settings) -> Result<Value, VlmError> {
    client.call(settings, "describe it", &[], &json!({"type": "object"}), 50)
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(10), "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// `ask` on its own thread; the result comes back on the channel.
fn ask_in_background(
    client: &Arc<VlmClient>,
    settings: &Settings,
) -> mpsc::Receiver<Result<Value, VlmError>> {
    let (tx, rx) = mpsc::channel();
    let (client, settings) = (client.clone(), settings.clone());
    std::thread::spawn(move || {
        let _ = tx.send(ask(&client, &settings));
    });
    rx
}

#[test]
fn stop_ends_a_one_hour_wait_for_a_rate_limit_within_seconds() {
    let server = Fake::start(|_| limited());
    let (client, stop, notes) = run_client(Arc::new(RealClock::default()));
    let result = ask_in_background(&client, &opencode(&server.base));
    until("the wait is announced", || {
        !notes.lock().unwrap().is_empty()
    });
    assert!(
        result.recv_timeout(Duration::from_millis(300)).is_err(),
        "still waiting"
    );

    let pressed = Instant::now();
    stop.store(true, Ordering::Relaxed);
    let result = result
        .recv_timeout(Duration::from_secs(3))
        .expect("Stop ends the wait");
    assert!(matches!(result, Err(VlmError::Stopped)), "{result:?}");
    assert!(pressed.elapsed() < Duration::from_secs(2));
    assert_eq!(server.seen(), 1, "nothing was asked again");

    let notes = notes.lock().unwrap();
    assert_eq!(
        notes.len(),
        2,
        "said once, and gone with the stop: {notes:?}"
    );
    assert_eq!(notes[0].0, "OpenCode");
    slow_down(&notes[0].1, 3600.0);
    assert_eq!(notes[1], ("OpenCode".to_string(), None));
    assert!(!format!("{notes:?}").contains(KEY));
}

#[test]
fn a_stop_that_lands_just_before_the_wait_begins_is_not_missed() {
    let (client, stop, _notes) = run_client(Arc::new(RealClock::default()));
    // The answer is on its way back when Stop is pressed: the run's stop flag
    // is set before the worker ever starts to wait.
    let server = Fake::start(move |_| {
        stop.store(true, Ordering::Relaxed);
        limited()
    });
    let began = Instant::now();
    let result = ask_in_background(&client, &opencode(&server.base))
        .recv_timeout(Duration::from_secs(3))
        .expect("the wait never starts");
    assert!(matches!(result, Err(VlmError::Stopped)), "{result:?}");
    assert!(began.elapsed() < Duration::from_secs(2));
}

#[test]
fn several_workers_refused_together_give_one_line() {
    // Refused only once all four have asked: a worker that comes after the
    // first refusal waits without asking.
    let all = Barrier::new(4);
    let server = Fake::start(move |_| {
        all.wait();
        limited()
    });
    let (client, stop, notes) = run_client(Arc::new(Frozen));
    let workers: Vec<_> = (0..4)
        .map(|_| ask_in_background(&client, &opencode(&server.base)))
        .collect();
    until("every worker was refused", || server.seen() == 4);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        notes.lock().unwrap().len(),
        1,
        "{:?}",
        notes.lock().unwrap()
    );

    stop.store(true, Ordering::Relaxed);
    for worker in workers {
        let result = worker.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(matches!(result, Err(VlmError::Stopped)));
    }
    assert_eq!(
        notes.lock().unwrap().len(),
        2,
        "the stop clears it once, not once per worker"
    );
}

#[test]
fn the_wait_goes_when_work_carries_on() {
    let server = Fake::start(|n| {
        if n == 0 {
            (429, vec![("Retry-After", "120")], "{}")
        } else {
            (200, vec![], OPENAI_OK)
        }
    });
    let (client, _stop, notes) = run_client(Arc::new(Virtual::default()));
    ask(&client, &opencode(&server.base)).expect("answered after the wait");
    let notes = notes.lock().unwrap();
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert_eq!(notes[0].0, "OpenCode");
    slow_down(&notes[0].1, 120.0);
    assert_eq!(notes[1], ("OpenCode".to_string(), None));
}

#[test]
fn a_short_back_off_is_not_worth_a_line() {
    let server = Fake::start(|n| {
        if n == 0 {
            (429, vec![("Retry-After", "3")], "{}")
        } else {
            (200, vec![], OPENAI_OK)
        }
    });
    let (client, _stop, notes) = run_client(Arc::new(Virtual::default()));
    ask(&client, &opencode(&server.base)).unwrap();
    assert!(notes.lock().unwrap().is_empty());
}

#[test]
fn a_limit_on_one_service_does_not_hold_back_another() {
    let limited_server = Fake::start(|_| limited());
    let free_server = Fake::start(|_| (200, vec![], OPENAI_OK));
    let (client, stop, notes) = run_client(Arc::new(Frozen));
    let held = ask_in_background(&client, &opencode(&limited_server.base));
    until("the first service limits the run", || {
        !notes.lock().unwrap().is_empty()
    });

    let began = Instant::now();
    let other = ask_in_background(&client, &opencode(&free_server.base))
        .recv_timeout(Duration::from_secs(3))
        .expect("the other service answers at once");
    assert!(other.is_ok(), "{other:?}");
    assert!(began.elapsed() < Duration::from_secs(2));

    stop.store(true, Ordering::Relaxed);
    assert!(matches!(
        held.recv_timeout(Duration::from_secs(3)).unwrap(),
        Err(VlmError::Stopped)
    ));
}

/// Answers only when as many requests as `all` counts are inside at once.
fn once_together(all: &Arc<Barrier>) -> impl Fn(usize) -> Reply + Send + Sync + 'static {
    let all = all.clone();
    move |_| {
        all.wait();
        (200, vec![], OLLAMA_OK)
    }
}

/// `workers` asks at once through one client; every one must be inside the
/// server at the same time.
fn together(client: &Arc<VlmClient>, settings: &Settings, workers: usize) {
    let results: Vec<_> = (0..workers)
        .map(|_| ask_in_background(client, settings))
        .collect();
    for result in results {
        let result = result.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(result.is_ok(), "{result:?}");
    }
}

#[test]
fn workers_on_one_ollama_host_run_at_the_same_time() {
    let server = Fake::start(once_together(&Arc::new(Barrier::new(4))));
    let (client, _stop, _notes) = run_client(Arc::new(RealClock::default()));
    together(&client, &ollama(&server.base), 4);
    assert_eq!(server.peak(), 4);
}

#[test]
fn workers_on_one_least_busy_service_run_at_the_same_time() {
    let server = Fake::start(once_together(&Arc::new(Barrier::new(4))));
    let settings = Settings {
        vlm_strategy: "least_busy".into(),
        vlm_services: vec![service("only", &server.base)],
        vlm_timeout: 20.0,
        ..Settings::default()
    };
    let (client, _stop, _notes) = run_client(Arc::new(RealClock::default()));
    together(&client, &settings, 4);
    assert_eq!(server.peak(), 4);
}

#[test]
fn least_busy_spreads_workers_over_the_services_without_waiting() {
    let all = Arc::new(Barrier::new(4));
    let first = Fake::start(once_together(&all));
    let second = Fake::start(once_together(&all));
    let settings = Settings {
        vlm_strategy: "least_busy".into(),
        vlm_services: vec![service("a", &first.base), service("b", &second.base)],
        vlm_timeout: 20.0,
        ..Settings::default()
    };
    let (client, _stop, _notes) = run_client(Arc::new(RealClock::default()));
    together(&client, &settings, 4);
    assert_eq!((first.peak(), second.peak()), (2, 2));
}

#[test]
fn the_refused_count_is_the_runs_not_each_workers() {
    let server = Fake::start(|_| (401, vec![], r#"{"error":{"message":"bad key"}}"#));
    let (client, _stop, _notes) = run_client(Arc::new(RealClock::default()));
    let settings = opencode(&server.base);
    let crop = Rgb {
        width: 8,
        height: 8,
        data: vec![128; 8 * 8 * 3],
    };
    // Three workers refused twice each: no worker alone reaches the limit.
    assert!(2 < GIVE_UP_AFTER as usize && 3 * 2 > GIVE_UP_AFTER as usize);
    let gave_up = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..3 {
            scope.spawn(|| {
                for _ in 0..2 {
                    let result =
                        describe_with_reply(&client, &crop, &settings, false, &VlmHints::default());
                    if matches!(result, Err(VlmError::Misconfigured(_))) {
                        gave_up.fetch_add(1, Ordering::SeqCst);
                    }
                }
            });
        }
    });
    assert_eq!(server.seen(), 6);
    assert_eq!(gave_up.load(Ordering::SeqCst), 2, "the 5th and the 6th");
}
