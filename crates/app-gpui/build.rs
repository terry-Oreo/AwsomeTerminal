fn main() {
    println!("cargo:rerun-if-changed=src/finder.m");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        cc::Build::new()
            .file("src/finder.m")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("oreoterm_finder");
    }
}
