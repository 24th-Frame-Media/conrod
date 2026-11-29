fn main() {
    // The WebGPU execution provider's `libwebgpu_dawn.so` sits beside the binary
    // in a build tree and in `lib/conrod` in a package.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo:rustc-link-arg-bins=-Wl,-rpath,$ORIGIN:$ORIGIN/../lib/conrod");
    }
}
