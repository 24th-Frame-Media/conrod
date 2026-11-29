//! Smoke test and timing for the in-process decision model through the real
//! engine service (gating, VRAM query, load, the slot):
//!
//!   decider_smoke <auto|int8|int4|2b> <image>...
//!
//! Per image it asks the motorsport moment vocabulary plus strength, then a
//! shoot-type choice, and prints the answers, the latency and the card's used
//! VRAM. The last image is also asked as a one-frame "burst peak" request.
use conrod_core::decision;
use conrod_core::profile::ShootPreset;
use conrod_core::settings::Settings;
use conrod_decider::vram;
use conrod_engine::decider::service;
use std::time::Instant;

fn used_mib() -> u64 {
    vram::query().map_or(0, |g| (g.total - g.free) >> 20)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let quant = args.first().expect("quant: auto|int8|int4|2b").clone();
    let images = &args[1..];
    let settings = Settings {
        use_decider: true,
        decider_quant: quant,
        ..Settings::default()
    };
    service().configure(&settings);
    println!("status before: {}", service().status());
    let base = used_mib();
    println!("vram used before load: {base} MiB");
    let vocab = conrod_core::moments::vocabulary(ShootPreset::Motorsport);
    let context = "A motorsport photo shoot: cars and bikes racing, drifting or on track.";
    let kinds = [
        ("motorsport", "cars or bikes racing, drifting, track days"),
        ("portrait", "people posed for the camera"),
        ("wildlife", "birds and animals"),
        ("landscape", "scenery without a subject"),
        ("event", "parties, shows, gatherings"),
    ];
    for (n, image) in images.iter().enumerate() {
        let name = image.rsplit('/').next().unwrap_or(image);
        let request = decision::moment_request(context, vocab, vec![image.clone()]);
        let t = Instant::now();
        let reply = service().decide(name, None, &request);
        let moments_ms = t.elapsed().as_millis();
        match reply {
            Ok(r) => {
                let v = decision::read_moments(&r, vocab);
                let mut top: Vec<_> = v.readings.iter().collect();
                top.sort_by(|a, b| b.p.total_cmp(&a.p));
                let top: Vec<String> = top
                    .iter()
                    .take(3)
                    .map(|m| format!("{}={:.2}", m.tag, m.p))
                    .collect();
                println!(
                    "{name}: moments {moments_ms} ms strength={:?} top[{}]",
                    v.strength.map(|s| (s * 100.0).round() / 100.0),
                    top.join(" ")
                );
            }
            Err(e) => println!("{name}: moments ERROR {e}"),
        }
        if n == 0 {
            println!("vram used after first load+request: {} MiB", used_mib());
        }
        let request = decision::type_request(context, &kinds, vec![image.clone()]);
        let t = Instant::now();
        match service().decide(name, None, &request) {
            Ok(r) => println!(
                "{name}: type {} ms -> {:?}",
                t.elapsed().as_millis(),
                decision::read_type(&r)
            ),
            Err(e) => println!("{name}: type ERROR {e}"),
        }
    }
    if images.len() >= 3 {
        let burst: Vec<String> = images.iter().take(4).cloned().collect();
        let n = burst.len();
        let request = decision::peak_request(context, burst);
        let t = Instant::now();
        match service().decide("burst", None, &request) {
            Ok(r) => println!(
                "burst of {n}: peak {} ms -> {:?}",
                t.elapsed().as_millis(),
                decision::read_peak(&r, n)
            ),
            Err(e) => println!("burst ERROR {e}"),
        }
    }
    println!("vram used at end: {} MiB", used_mib());
    println!("status after: {}", service().status());
}
