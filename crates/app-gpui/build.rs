fn main() {
    println!("cargo:rerun-if-changed=src/finder.m");
    println!("cargo:rerun-if-changed=src/conflicts.m");
    println!("cargo:rerun-if-changed=src/hotkey.m");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-lib=framework=Carbon");
        cc::Build::new()
            .file("src/finder.m")
            .file("src/conflicts.m")
            .file("src/hotkey.m")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("oreoterm_finder");
    }
}
