fn main() {
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        windows_resources();
    }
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

#[cfg(windows)]
fn windows_resources() {
    use std::{env, path::PathBuf, process::Command};
    println!("cargo:rerun-if-changed=../../ui-design/icon/AppIcon.ico");
    println!("cargo:rerun-if-changed=windows.rc");
    println!("cargo:rerun-if-env-changed=GPUI_FXC_PATH");
    let resource = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("OreoTerm.res");
    let compiler = env::var_os("GPUI_FXC_PATH")
        .map(|fxc| PathBuf::from(fxc).with_file_name("rc.exe"))
        .or_else(|| {
            let sdk = find_msvc_tools::find_windows_sdk(&env::var("CARGO_CFG_TARGET_ARCH").ok()?)?;
            sdk.path()
                .map(|dir| dir.join("rc.exe"))
                .find(|path| path.is_file())
        })
        .unwrap_or_else(|| "rc.exe".into());
    let status = Command::new(compiler)
        .args(["/nologo", "/fo"])
        .arg(&resource)
        .args([
            "/d",
            &format!("VERSION={}", env!("CARGO_PKG_VERSION").replace('.', ",")),
            "/d",
            &format!("VERSION_STR=\"{}\"", env!("CARGO_PKG_VERSION")),
            "windows.rc",
        ])
        .status()
        .expect("run Windows SDK resource compiler");
    assert!(status.success(), "compile OreoTerm resources");
    println!("cargo:rustc-link-arg-bin=app-gpui={}", resource.display());
    // Native prompts use TaskDialogIndirect from Common Controls v6.
    println!("cargo:rustc-link-arg-bin=app-gpui=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg-bin=app-gpui=/MANIFESTDEPENDENCY:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\""
    );
}
