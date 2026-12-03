//! Dump the Decision request Conrod would send for one frame of every preset.
//!
//! The v4 decider was trained on `data/decider_v4_train.jsonl` in the models repo;
//! Phase 5 of `docs/v4-upgrade-plan.md` diffs these dumps against those rows. The
//! image is a 1x1 JPEG placeholder, because only the text matters here.
//!
//!     cargo run -p conrod-engine --example request_dump -- [OUT.jsonl]
use conrod_core::decision;
use conrod_core::moments::vocabulary;
use conrod_core::profile::ShootPreset;

/// A 1x1 white JPEG, base64.
const TINY_JPEG: &str = "/9j/4AAQSkZJRgABAQEAYABgAAD/2wBDAAgGBgcGBQgHBwcJCQgKDBQNDAsLDBkSEw8UHRofHh0aHBwgJC4nICIsIxwcKDcpLDAxNDQ0Hyc5PTgyPC4zNDL/wAALCAABAAEBAREA/8QAFAABAAAAAAAAAAAAAAAAAAAACf/EABQQAQAAAAAAAAAAAAAAAAAAAAD/2gAIAQEAAD8AKp//2Q==";

fn main() {
    let out = std::env::args().nth(1);
    let image = format!("data:image/jpeg;base64,{TINY_JPEG}");
    let mut lines = Vec::new();
    for preset in ShootPreset::ALL {
        let vocab = vocabulary(preset);
        if vocab.is_empty() {
            continue;
        }
        let request = decision::moment_request(
            preset.prompt_context(),
            vocab,
            vec![image.clone()],
        );
        lines.push(
            serde_json::json!({
                "preset": preset.name(),
                "vocabulary_len": vocab.len(),
                "request": request,
            })
            .to_string(),
        );
    }
    match out {
        Some(path) => {
            std::fs::write(&path, lines.join("\n") + "\n").expect("write dump");
            println!("wrote {path}: {} requests", lines.len());
        }
        None => println!("{}", lines.join("\n")),
    }
}
