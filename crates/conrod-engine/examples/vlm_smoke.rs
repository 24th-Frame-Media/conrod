//! Smoke test and timing for the built-in vision model (the llama-server
//! Conrod launches itself) on already-cropped subject images:
//!
//!   vlm_smoke <car|bike> <crop.jpg>...
//!
//! It asks with the app's own prompt and JSON schema, so the model that
//! `models::find` resolves (the spotter pair when installed, else Qwen3-VL-8B)
//! answers exactly as it would in an Identify run. Prints each answer, the
//! latency, and the card's used VRAM.
use conrod_core::settings::{Settings, VlmService};
use conrod_decider::vram;
use conrod_io::vlm::{self, RealClock, VlmClient};
use std::process::Command;
use std::sync::Arc;
use std::time::Instant;

fn used_mib() -> u64 {
    vram::query().map_or(0, |g| (g.total - g.free) >> 20)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let bike = args.first().is_some_and(|k| k == "bike");
    conrod_engine::builtin_vlm::register();
    let settings = Settings {
        use_vlm: true,
        vlm_provider: "builtin".into(),
        vlm_services: vec![VlmService {
            id: "builtin".into(),
            provider: "builtin".into(),
            enabled: true,
            ..VlmService::default()
        }],
        ..Settings::default()
    };
    let io_settings = conrod_io::settings::Settings::from_core(&settings);
    let client = VlmClient::new(Arc::new(RealClock::default()));
    let prompt = if bike {
        vlm::BIKE_PROMPT
    } else {
        vlm::CAR_PROMPT
    };
    let shape = vlm::ReplyShape::for_read(bike, vlm::SubjectKind::Road);
    let schema = vlm::schema_for(true, shape);
    println!("vram used before: {} MiB", used_mib());
    for (n, path) in args[1..].iter().enumerate() {
        let b64 = Command::new("base64")
            .args(["-w0", path])
            .output()
            .unwrap()
            .stdout;
        let image = String::from_utf8(b64).unwrap();
        let t = Instant::now();
        let reply = client.call(&io_settings, prompt, &[image], &schema, 600);
        let ms = t.elapsed().as_millis();
        let name = path.rsplit('/').next().unwrap_or(path);
        match reply {
            Ok(v) => println!("{name}: {ms} ms {v}"),
            Err(e) => println!("{name}: {ms} ms ERROR {e:?}"),
        }
        if n == 0 {
            println!("vram used after first load+request: {} MiB", used_mib());
        }
    }
    println!("vram used at end: {} MiB", used_mib());
    vlm::release_builtin();
}
