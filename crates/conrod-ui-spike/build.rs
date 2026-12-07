fn main() {
    // The Slint compiler recurses over each expression, and the window's
    // key handler is deep enough to overflow the 1 MB a build script's main
    // thread has on Windows (Linux gives it 8).
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(|| {
            let debug = std::env::var("PROFILE").as_deref() == Ok("debug");
            let config = slint_build::CompilerConfiguration::new()
                .with_style("fluent-dark".into())
                .with_debug_info(debug);
            slint_build::compile_with_config("ui/spike.slint", config)
                .expect("the Slint UI compiles")
        })
        .expect("a thread for the Slint compiler")
        .join()
        .expect("the Slint compiler's thread");
}
