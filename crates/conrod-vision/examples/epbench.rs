//! Detector speed per execution provider: `epbench <model.onnx> [cpu|gpu] [runs]`.
use conrod_vision::detect::{DetectOptions, Detector, Device};
use conrod_vision::imageops::Rgb;
use std::time::Instant;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let device = if a.get(2).map(String::as_str) == Some("gpu") {
        Device::Auto
    } else {
        Device::Cpu
    };
    let runs: usize = a.get(3).and_then(|n| n.parse().ok()).unwrap_or(20);
    let mut det = Detector::load(std::path::Path::new(&a[1]), device).expect("load");
    println!("device: {}", det.device);
    let (w, h) = (3000, 2000);
    let data = (0..w * h * 3)
        .map(|i| ((i * 7 + i / 3000) % 251) as u8)
        .collect();
    let frame = Rgb {
        width: w,
        height: h,
        data,
    };
    let opts = DetectOptions::default();
    det.detect(&frame, &opts).expect("warm-up");
    let t = Instant::now();
    for _ in 0..runs {
        det.detect(&frame, &opts).expect("detect");
    }
    let s = t.elapsed().as_secs_f64();
    println!("{runs} frames in {s:.2}s = {:.1} fps", runs as f64 / s);
}
